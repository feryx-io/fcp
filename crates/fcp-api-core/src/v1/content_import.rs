//! A node's records moved out of its file into their tables
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.9, C9).
//!
//! The node's import at its first start ([`fcp_settings::delivery::ImportRequest`])
//! carries the records of each content group its kind has moved
//! ([`fcp_settings::content`]), as the node reads them. Each group is moved
//! once per node, recorded as an import under
//! [`fcp_settings::content::once`]; from then the node builds from the table
//! and its file's records are drift.
//!
//! **Trunks (C9a).** Each of the node's `[[trunks]]` becomes a platform
//! trunk (no tenant) with its file's key (`platform:<name>`, so health,
//! leases, registrations and records keep naming it as before), used by the
//! node's kind. A platform trunk of that name already there stands as it
//! is: it is the one carrier, so the node's kind is added to its users, and
//! where this node's copy differs the difference is named for an
//! administrator to settle at System › Platform Trunks.
//!
//! **Queues (C9b).** Each of a call manager's `[queue.queues.*]` becomes a
//! row of `queue_configs` in the node's default tenant (its
//! `service.default_tenant_id`, as its file or import file sets it, else
//! the store's for it, else the nil tenant), named by its file key. A queue
//! of that name already in the tenant is the same queue (another call
//! manager of the deployment moved it first): it stands, and where this
//! node's copy differs the difference is named. A new queue whose number
//! is taken in the tenant — by another queue, an extension, a parking lot
//! or a room — refuses the move, as two queues in a file answering one
//! number do.
//!
//! **Hunt and pickup groups (C9c).** A call manager's `[pbx.hunt_groups]`
//! become rows of `hunt_groups`, each in its own `tenant` or else the
//! node's default tenant (as queues), keyed by number; its
//! `[pbx.pickup_groups]` rows of `pickup_groups` in the default tenant,
//! keyed by name. A group of that number (or name) already in the tenant
//! stands, its differences named. A new hunt group whose number is taken,
//! a new pickup group sharing a member with another of the tenant's, or a
//! group failing its check refuses that key's move whole.
//!
//! **Account codes (C9c2).** A call manager's `[pbx.cmc]` and `[pbx.fac]`
//! each become their rule of the default tenant's `account_code_policies`
//! and their codes: matter codes in `client_matter_codes`, authorization
//! codes in `authorization_codes` (sealed, named `fac-1`, `fac-2`, … by
//! their place in the file). A rule the tenant has set already (on, or
//! naming numbers) stands, its differences named; a code already there
//! stands. A code failing its check refuses that key's move whole. Codes in
//! a file were never asked for; once moved, they are (§2.9).
//!
//! **Header rules (C9d).** An SBC's `[core.header_manipulation] rules` and a
//! call manager's `[header_manipulation] rules` become the platform's
//! `header_rules`, by name, as a trunk names them. A rule of that name
//! already there stands (the same rule another node moved), its differences
//! named. A rule failing its check (a pattern that does not compile
//! included) or two of the file's with one name refuse the key's move whole.
//!
//! **Access rules (C9d2).** An SBC's `[core.security] signaling_acl` and a
//! call manager's `[security] acl` become rows of `sip_source_rules` naming
//! the node's kind as their `service`, translated from the file's ordered
//! list ([`fcp_sip::access_rules::from_acl`]): an entry an earlier one
//! contains is dropped, and a `Deny` default becomes a deny of `0.0.0.0/0`
//! and `::/0`. The first node of a kind to move writes its list, all or
//! none; a later node's list, where it differs from the table's, has its
//! differences named for an administrator to settle at System › Sign-in
//! security; that node goes on refusing what its file's list refuses while
//! the list stays there ([`fcp_sip::access_rules::AccessRules::with_file`]).
//! A list that does not read or check refuses the move.
//!
//! **Push apps (C9e).** A call manager's or registrar's `[[push.apns]]`,
//! `[[push.fcm]]` and `[push.relay]` become rows of `push_apps`: an Apple
//! team, a Firebase project, the one relay. The node reads each `key_file`
//! and `service_account_file` before it sends them
//! ([`fcp_settings::content::inlined_files`]), so the key or service
//! account is sealed in the row's secret, never shown again. An app of that
//! team or project (or a relay) already there stands, its differences named
//! (a secret's as `secret`, never its value); an entry that does not check,
//! two with one team or project, or a file the node could not read refuses
//! that key's move whole.
//!
//! **Speech providers (C9e).** The TTS server's `[[tts.providers]]` and
//! `[stt.providers.<name>]` become rows of `speech_accounts` without a
//! tenant, in the shape the file gave them (the entry, its `type` its
//! kind), their `api_key`, `secret_access_key` and `auth_token` sealed. A
//! provider of that purpose and name already there stands, its differences
//! named; an entry that does not read as the server reads it refuses that
//! key's move whole.

//!
//! **SIPREC (C9d3).** An SBC's `[core.siprec] servers` and `rules` become
//! the platform's `siprec` rows, servers and rules by name. One of that name
//! and kind already there stands (the same server another SBC moved), its
//! differences named. One failing its check (a rule's pattern that does not
//! compile included) or two of the file's with one name refuse the key's
//! move whole. The policy stays each SBC's setting.
//!
//! **Platform webhooks (C9f1).** A call manager's `[events] webhooks` become
//! the platform's rows of `webhook_endpoints` (no tenant), one per URL, the
//! file's `event_types` as their categories and its secret sealed. One to
//! that URL already there stands (the same webhook another call manager
//! moved), its differences named. A URL that does not read, an unknown
//! category or two of the file's to one URL refuse the key's move whole.
//!
//! **Least-cost routes (C9f1).** An SBC's `[core.lcr] routes` become the
//! platform's rows of `lcr_routes` (no tenant), each naming the platform
//! trunk of its `trunk_name` by id (moved before them, at the same start).
//! A route of that prefix and trunk already there stands, its differences
//! named. A route failing the table's check, naming no platform trunk, or
//! two of the file's for one prefix and trunk refuse the key's move whole.
//!
//! **DID routes (C9f2).** The IVR's `[flows] routes` and the voicemail
//! server's `[voicemail] routes` become numbers' destinations: each route's
//! `did` (E.164, or its digits without the `+`) is the number in
//! `phone_numbers` — made, active, in the destination's tenant when there is
//! none — and its line binding says where it goes: `ivr` naming the flow, or
//! `voicemail` owned by the mailbox's owner. A flow's tenant is the
//! number's; a flow without one is given the number's (else the IVR's
//! default tenant's). A number already bound stands, its differences named.
//! A voicemail route by a name its mailbox already answers (its id, its
//! extension, its owner's, its line's number) needs nothing. A `did` that is
//! no number, a flow or mailbox that is not there, a number of another
//! tenant than its destination's, a mailbox that is not its owner's, or two
//! of the file's for one number refuse the key's move whole.
//!
//! **The gateway's emergency numbers (C9f2).** The WebRTC gateway's
//! `[e911]` lists are held by the tenants' `emergency_configs`, which it now
//! classifies by together with the platform's defaults
//! (`GET /internal/v1/emergency-numbers`). Nothing is written: each entry
//! some tenant's list (or the default) holds is named with who holds it,
//! and one none holds refuses the key's move whole, for an administrator to
//! give it to the tenants that dial it.

use crate::error::ApiError;
use crate::state::ApiState;
use crate::v1::settings::internal;
use fcp_core::settings::{NewSettingsImport, SettingsStore};
use fcp_core::storage::QueueConfigStore;
use fcp_core::storage::TrunkStore;
use fcp_core::{QueueConfigId, QueueConfigRecord, TenantId, Trunk, TrunkId};
use fcp_settings::content::{self, Table};
use fcp_settings::delivery::ImportRequest;
use serde_json::{json, Value};

/// Move the records of each group `input`'s kind moves that its node has
/// not moved yet; what each did, line by line.
pub async fn move_node_content(
    state: &ApiState,
    store: &dyn SettingsStore,
    input: &ImportRequest,
) -> Result<Vec<String>, ApiError> {
    let mut lines = Vec::new();
    for m in content::moved_for(&input.service) {
        // A node that keeps none moves nothing: the first start that finds
        // some moves them (§2.9).
        let Some(records) = input.content.get(m.key) else {
            continue;
        };
        let once = content::once(m.kind, &input.node, m.key);
        if store.settings_import_done(&once).await.map_err(internal)? {
            continue;
        }
        let moved = match m.table {
            Table::Trunks => move_trunks(state, m.kind, m.key, records).await?,
            Table::Queues => move_queues(state, store, input, m.key, records).await?,
            Table::HuntGroups => move_hunt_groups(state, store, input, m.key, records).await?,
            Table::PickupGroups => move_pickup_groups(state, store, input, m.key, records).await?,
            Table::MatterCodes | Table::AuthorizationCodes => {
                move_account_codes(state, store, input, m.table, m.key, records).await?
            }
            Table::HeaderRules => move_header_rules(state, m.kind, m.key, records).await?,
            Table::AccessRules => {
                move_access_rules(state, &input.node, m.kind, m.key, records).await?
            }
            Table::SiprecServers | Table::SiprecRules => {
                move_siprec(state, m.table, m.kind, m.key, records).await?
            }
            Table::PushApps => move_push_apps(state, m.kind, m.key, records).await?,
            Table::SpeechProviders => move_speech_providers(state, m.kind, m.key, records).await?,
            Table::PlatformWebhooks => {
                move_platform_webhooks(state, m.kind, m.key, records).await?
            }
            Table::LcrRoutes => move_lcr_routes(state, m.kind, m.key, records).await?,
            Table::FlowRoutes => move_flow_routes(state, store, input, m.key, records).await?,
            Table::VoicemailRoutes => move_voicemail_routes(state, m.kind, m.key, records).await?,
            Table::EmergencyNumbers => {
                move_emergency_numbers(state, m.kind, m.key, records).await?
            }
        };
        store
            .save_settings_import(&NewSettingsImport {
                source: "content".into(),
                kind: Some(m.kind.to_string()),
                node: Some(input.node.clone()),
                once: Some(once),
                change: None,
                conflicts: Vec::new(),
                report: json!({
                    "key": m.key,
                    "table": m.table.as_str(),
                    "moved": moved,
                }),
                actor: format!("node {}", input.node),
            })
            .await
            .map_err(internal)?;
        tracing::info!(
            node = %input.node,
            kind = m.kind,
            key = m.key,
            table = m.table.as_str(),
            records = ?moved,
            "Settings: a node's records moved to their table"
        );
        lines.extend(moved);
    }
    Ok(lines)
}

/// A trunk as compared with another of its name: what the store keeps of
/// it, without what says whose and when.
fn comparable(trunk: &Trunk) -> Value {
    let mut t = trunk.clone();
    t.id = TrunkId::from_string(String::new());
    t.tenant_id = None;
    t.used_by.clear();
    t.created_at = std::time::UNIX_EPOCH;
    t.updated_at = std::time::UNIX_EPOCH;
    // The store keeps an unset expiry as an hour, and an empty digit plan
    // as none.
    t.register_expiry = Some(t.register_expiry.unwrap_or(3600));
    if t.egress_number_transform.as_ref().is_some_and(|n| {
        n.strip_leading == 0 && n.strip_prefixes.is_empty() && n.prepend.is_empty()
    }) {
        t.egress_number_transform = None;
    }
    serde_json::to_value(t).unwrap_or(Value::Null)
}

/// The fields two trunks of one name disagree on.
fn differences(a: &Trunk, b: &Trunk) -> Vec<String> {
    let (a, b) = (comparable(a), comparable(b));
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = a
        .keys()
        .chain(b.keys())
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

fn storage_error(e: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(format!("trunks: {e}"))
}

/// The tenant a call manager's own queues are in: its
/// `service.default_tenant_id` as it sent it, else the store's for it,
/// else the nil tenant (the setting's default).
async fn node_tenant(
    store: &dyn SettingsStore,
    input: &ImportRequest,
) -> Result<TenantId, ApiError> {
    const KEY: &str = "service.default_tenant_id";
    let value = match input.content.get(KEY) {
        Some(v) => Some(v.clone()),
        None => {
            crate::v1::settings_delivery::delivery_for(store, &input.node, &input.service, None)
                .await?
                .and_then(|d| {
                    d.config
                        .get("service")
                        .and_then(|s| s.get("default_tenant_id"))
                        .cloned()
                })
        }
    };
    match value {
        None | Some(Value::Null) => Ok(TenantId::nil()),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(TenantId::nil()),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| {
            ApiError::BadRequest(format!(
                "{}'s `{KEY}` {v} is not a tenant: {e}",
                input.service
            ))
        }),
    }
}

/// A queue as compared with another of its name: what the store keeps of
/// it, without what says which row and when.
fn comparable_queue(queue: &QueueConfigRecord) -> Value {
    let mut q = queue.clone();
    q.id = QueueConfigId::from_string(String::new());
    q.created_at = std::time::UNIX_EPOCH;
    q.updated_at = std::time::UNIX_EPOCH;
    serde_json::to_value(q).unwrap_or(Value::Null)
}

fn queue_differences(a: &QueueConfigRecord, b: &QueueConfigRecord) -> Vec<String> {
    let (a, b) = (comparable_queue(a), comparable_queue(b));
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = Vec::new();
    for k in a.keys().chain(b.keys()) {
        if k == "options" {
            let empty = serde_json::Map::new();
            let (oa, ob) = (
                a.get(k).and_then(Value::as_object).unwrap_or(&empty),
                b.get(k).and_then(Value::as_object).unwrap_or(&empty),
            );
            for o in oa.keys().chain(ob.keys()) {
                if oa.get(o) != ob.get(o) {
                    keys.push(format!("options.{o}"));
                }
            }
        } else if a.get(k) != b.get(k) {
            keys.push(k.clone());
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

/// The fields two copies of a record differ in, beside which row and when.
fn record_differences(a: &impl serde::Serialize, b: &impl serde::Serialize) -> Vec<String> {
    let (a, b) = (
        serde_json::to_value(a).unwrap_or(Value::Null),
        serde_json::to_value(b).unwrap_or(Value::Null),
    );
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = a
        .keys()
        .chain(b.keys())
        .filter(|k| !matches!(k.as_str(), "id" | "created_at" | "updated_at"))
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

fn stands(what: &str, differs: Vec<String>) -> String {
    let mut line = format!("{what}: one was in the tenant; it stands");
    if !differs.is_empty() {
        line.push_str(&format!(
            ", and this node's differs in {} (settle it in the admin)",
            differs.join(", ")
        ));
    }
    line
}

async fn move_hunt_groups(
    state: &ApiState,
    store: &dyn SettingsStore,
    input: &ImportRequest,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    let kind = input.service.as_str();
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("groups are kept in the database, which is not here".into())
    })?;
    let groups_store = storage
        .pbx_group_store()
        .ok_or_else(|| ApiError::ServiceUnavailable("no store for hunt groups here".into()))?;
    let groups: std::collections::BTreeMap<String, fcp_pbx::config::HuntGroupConfig> =
        serde_json::from_value(records.clone())
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    let tenant = node_tenant(store, input).await?;
    let mut fresh = Vec::new();
    let mut lines = Vec::new();
    let mut stored = std::collections::HashMap::new();
    for (extension, group) in &groups {
        let record = group.to_record(extension.trim(), tenant);
        record
            .validate()
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s hunt group {extension:?}: {e}")))?;
        if let std::collections::hash_map::Entry::Vacant(slot) = stored.entry(record.tenant_id) {
            slot.insert(
                groups_store
                    .list_hunt_groups(&record.tenant_id)
                    .await
                    .map_err(|e| ApiError::Internal(format!("hunt groups: {e}")))?,
            );
        }
        let what = format!("hunt group {extension:?}");
        match stored[&record.tenant_id]
            .iter()
            .find(|g| g.extension == record.extension)
        {
            Some(have) => lines.push(stands(&what, record_differences(have, &record))),
            None => {
                if let Some(why) =
                    crate::v1::pbx_groups::hunt_clash(storage, &record, false).await?
                {
                    return Err(ApiError::Conflict(format!(
                        "{kind}'s {what} in tenant {}: {why} already",
                        record.tenant_id
                    )));
                }
                fresh.push((what, record));
            }
        }
    }
    for (what, record) in fresh {
        groups_store
            .put_hunt_group(&record)
            .await
            .map_err(|e| ApiError::Internal(format!("hunt groups: {e}")))?;
        lines.push(format!(
            "{what}: moved to hunt_groups, in tenant {}",
            record.tenant_id
        ));
    }
    Ok(lines)
}

async fn move_pickup_groups(
    state: &ApiState,
    store: &dyn SettingsStore,
    input: &ImportRequest,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    let kind = input.service.as_str();
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("groups are kept in the database, which is not here".into())
    })?;
    let groups_store = storage
        .pbx_group_store()
        .ok_or_else(|| ApiError::ServiceUnavailable("no store for pickup groups here".into()))?;
    let groups: std::collections::BTreeMap<String, fcp_pbx::config::PickupGroupConfig> =
        serde_json::from_value(records.clone())
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    let tenant = node_tenant(store, input).await?;
    let mut all = groups_store
        .list_pickup_groups(&tenant)
        .await
        .map_err(|e| ApiError::Internal(format!("pickup groups: {e}")))?;
    let mut fresh = Vec::new();
    let mut lines = Vec::new();
    for (name, group) in &groups {
        let record = group.to_record(name.trim(), tenant);
        record
            .validate()
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s pickup group {name:?}: {e}")))?;
        let what = format!("pickup group {name:?}");
        match all
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(&record.name))
        {
            Some(have) => lines.push(stands(&what, record_differences(have, &record))),
            None => {
                if let Some(why) = crate::v1::pbx_groups::pickup_clash(&record, &all) {
                    return Err(ApiError::Conflict(format!(
                        "{kind}'s {what} in tenant {tenant}: {why}"
                    )));
                }
                all.push(record.clone());
                fresh.push((what, record));
            }
        }
    }
    for (what, record) in fresh {
        groups_store
            .put_pickup_group(&record)
            .await
            .map_err(|e| ApiError::Internal(format!("pickup groups: {e}")))?;
        lines.push(format!(
            "{what}: moved to pickup_groups, in tenant {tenant}"
        ));
    }
    Ok(lines)
}

/// Whether a stored rule was ever set: on, or naming numbers. One that
/// was not is the policy row another kind's move made, and the file's
/// takes its place.
fn rule_set(rule: &fcp_core::account_codes::CodeRule) -> bool {
    rule.enabled || !rule.required_for.is_empty()
}

async fn move_account_codes(
    state: &ApiState,
    store: &dyn SettingsStore,
    input: &ImportRequest,
    table: Table,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::account_codes::AccountCodePolicy;
    let kind = input.service.as_str();
    let codes_store = state
        .storage
        .as_ref()
        .and_then(|s| s.account_code_store())
        .ok_or_else(|| {
            ApiError::ServiceUnavailable(
                "account codes are kept in the database, which is not here".into(),
            )
        })?;
    let storage_error = |e: anyhow::Error| ApiError::Internal(format!("account codes: {e}"));
    let tenant = node_tenant(store, input).await?;
    let (rule, which) = match table {
        Table::MatterCodes => {
            let file: fcp_pbx::config::CmcConfig = serde_json::from_value(records.clone())
                .map_err(|e| {
                    ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}"))
                })?;
            let (rule, codes) = file.to_records(tenant);
            (rule, Ok(codes))
        }
        _ => {
            let file: fcp_pbx::config::FacConfig = serde_json::from_value(records.clone())
                .map_err(|e| {
                    ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}"))
                })?;
            let (rule, codes) = file.to_records(tenant);
            (rule, Err(codes))
        }
    };
    let label = if matches!(table, Table::MatterCodes) {
        "cmc"
    } else {
        "fac"
    };
    rule.validate(label)
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}`: {e}")))?;

    // Every code checked before anything is written: the key moves whole
    // or not at all.
    let mut lines = Vec::new();
    let mut fresh_matter = Vec::new();
    let mut fresh_fac = Vec::new();
    match which {
        Ok(codes) => {
            let stored = codes_store
                .list_client_matter_codes(&tenant)
                .await
                .map_err(storage_error)?;
            for code in codes {
                code.validate().map_err(|e| {
                    ApiError::BadRequest(format!("{kind}'s matter code {:?}: {e}", code.code))
                })?;
                if stored
                    .iter()
                    .chain(&fresh_matter)
                    .any(|c| c.code == code.code)
                {
                    lines.push(format!(
                        "matter code {}: one was in the tenant; it stands",
                        code.code
                    ));
                } else {
                    fresh_matter.push(code);
                }
            }
        }
        Err(codes) => {
            let stored = codes_store
                .list_authorization_codes(&tenant)
                .await
                .map_err(storage_error)?;
            let mut next = 1;
            for mut code in codes {
                // The digits are a secret: a refusal names the code's place.
                code.validate().map_err(|e| {
                    ApiError::BadRequest(format!("{kind}'s authorization code {}: {e}", code.name))
                })?;
                if stored.iter().chain(&fresh_fac).any(|c| {
                    fcp_core::secret::constant_time_eq(c.code.as_bytes(), code.code.as_bytes())
                }) {
                    lines.push(format!(
                        "authorization code {}: one with its digits was in the tenant; it stands",
                        code.name
                    ));
                    continue;
                }
                // A name free in the tenant.
                while stored
                    .iter()
                    .chain(&fresh_fac)
                    .any(|c| c.name.eq_ignore_ascii_case(&format!("fac-{next}")))
                {
                    next += 1;
                }
                code.name = format!("fac-{next}");
                next += 1;
                fresh_fac.push(code);
            }
        }
    }

    let mut policy = codes_store
        .get_account_code_policy(&tenant)
        .await
        .map_err(storage_error)?;
    let have = policy.as_ref().map(|p| match table {
        Table::MatterCodes => &p.cmc,
        _ => &p.fac,
    });
    match have {
        Some(have) if rule_set(have) => {
            let differs = record_differences(have, &rule);
            lines.push(stands(&format!("the {label} rule"), differs));
        }
        _ => {
            let p = policy.get_or_insert_with(|| AccountCodePolicy::off(tenant));
            match table {
                Table::MatterCodes => p.cmc = rule,
                _ => p.fac = rule,
            }
            p.updated_at = std::time::SystemTime::now();
            codes_store
                .put_account_code_policy(p)
                .await
                .map_err(storage_error)?;
            lines.push(format!(
                "the {label} rule: moved to account_code_policies, in tenant {tenant}"
            ));
        }
    }
    for code in fresh_matter {
        codes_store
            .put_client_matter_code(&code)
            .await
            .map_err(storage_error)?;
        lines.push(format!(
            "matter code {}: moved to client_matter_codes, in tenant {tenant}",
            code.code
        ));
    }
    for code in fresh_fac {
        codes_store
            .put_authorization_code(&code)
            .await
            .map_err(storage_error)?;
        lines.push(format!(
            "authorization code {}: moved to authorization_codes, in tenant {tenant}",
            code.name
        ));
    }
    Ok(lines)
}

async fn move_queues(
    state: &ApiState,
    store: &dyn SettingsStore,
    input: &ImportRequest,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    let kind = input.service.as_str();
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("queues are kept in the database, which is not here".into())
    })?;
    let queues: std::collections::BTreeMap<String, fcp_queue::QueueConfig> =
        serde_json::from_value(records.clone())
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    let tenant = node_tenant(store, input).await?;
    // Every one checked before any is written: the node's queues move whole
    // or not at all, and it runs on its file until they do.
    let mut incoming = Vec::new();
    for (name, queue) in &queues {
        let record = queue.to_record(name, tenant);
        if name.trim().is_empty() || record.extension.trim().is_empty() {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s queue {name:?} needs a name and an extension"
            )));
        }
        let problems = record.options.problems();
        if !problems.is_empty() {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s queue {name:?}: {}",
                problems.join("; ")
            )));
        }
        if let Some((other, _)) = incoming
            .iter()
            .find(|(_, r): &&(String, QueueConfigRecord)| r.extension == record.extension)
        {
            return Err(ApiError::Conflict(format!(
                "{kind}'s queues {other:?} and {name:?} both answer at {}",
                record.extension
            )));
        }
        incoming.push((name.clone(), record));
    }
    let stored = storage
        .list_queue_configs(&tenant)
        .await
        .map_err(|e| ApiError::Internal(format!("queues: {e}")))?;
    let mut fresh = Vec::new();
    let mut lines = Vec::new();
    for (name, record) in incoming {
        match stored.iter().find(|q| q.name.eq_ignore_ascii_case(&name)) {
            Some(have) => {
                let differs = queue_differences(have, &record);
                let mut line =
                    format!("queue {name:?}: one of that name was in the tenant; it stands");
                if !differs.is_empty() {
                    line.push_str(&format!(
                        ", and this node's differs in {} (settle it at Queues)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
            None => {
                crate::v1::numbers::ensure_free(
                    storage,
                    &tenant,
                    std::slice::from_ref(&record.extension),
                    crate::v1::numbers::Owner::Queue(None),
                )
                .await
                .map_err(|e| match e {
                    ApiError::Conflict(why) => ApiError::Conflict(format!(
                        "{kind}'s queue {name:?} answers at {}: {why}",
                        record.extension
                    )),
                    other => other,
                })?;
                fresh.push((name, record));
            }
        }
    }
    for (name, record) in fresh {
        storage
            .put_queue_config(record)
            .await
            .map_err(|e| ApiError::Internal(format!("queues: {e}")))?;
        lines.push(format!(
            "queue {name:?}: moved to queue_configs, in tenant {tenant}"
        ));
    }
    Ok(lines)
}

async fn move_trunks(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("trunks are kept in the database, which is not here".into())
    })?;
    let trunks: Vec<Trunk> = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    // Every one checked before any is written: a node's records move whole
    // or not at all, and it runs on its file until they do.
    let mut incoming = Vec::new();
    for mut trunk in trunks {
        if trunk.tenant_id.is_some() || trunk.site_id.is_some() || trunk.link.is_some() {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s trunk {:?} names a tenant or a site: a node's own trunks are the \
                 platform's",
                trunk.name
            )));
        }
        if trunk.id.as_str().is_empty() {
            trunk.id = TrunkId::platform(&trunk.name);
        }
        trunk.used_by = vec![kind.to_string()];
        trunk
            .validate()
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}`: {e}")))?;
        incoming.push(trunk);
    }
    let mut stored: Vec<Trunk> = storage
        .list_all_trunks()
        .await
        .map_err(storage_error)?
        .into_iter()
        .filter(|t| t.tenant_id.is_none())
        .collect();
    let mut lines = Vec::new();
    let mut changed = false;
    for trunk in incoming {
        let existing = stored
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(&trunk.name));
        match existing {
            None => {
                storage
                    .put_trunk(trunk.clone())
                    .await
                    .map_err(storage_error)?;
                lines.push(format!(
                    "trunk {:?}: moved to the trunks table, for {kind}",
                    trunk.name
                ));
                changed = true;
                stored.push(trunk);
            }
            Some(have) => {
                let differs = differences(have, &trunk);
                let mut line = format!("trunk {:?}: one of that name was there", trunk.name);
                if have.used_by.is_empty() {
                    line.push_str(", used by every node");
                } else if !have.used_by.iter().any(|k| k == kind) {
                    have.used_by.push(kind.to_string());
                    have.updated_at = std::time::SystemTime::now();
                    storage
                        .put_trunk(have.clone())
                        .await
                        .map_err(storage_error)?;
                    changed = true;
                    line.push_str(&format!(", now used by {kind} too"));
                }
                if !differs.is_empty() {
                    line.push_str(&format!(
                        "; it stands, and this node's differs in {} (settle it at System › \
                         Platform Trunks)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
        }
    }
    if changed {
        crate::v1::trunks::announce_trunk_change(state, "platform", TenantId::nil()).await;
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_store_keeps_alike_is_alike() {
        let file: Trunk =
            serde_json::from_value(json!({"name": "carrier", "hosts": ["10.0.0.1"]})).unwrap();
        let mut stored = file.clone();
        stored.id = TrunkId::platform("carrier");
        stored.used_by = vec!["call-manager".into()];
        stored.register_expiry = Some(3600);
        assert!(differences(&file, &stored).is_empty());
        stored.hosts = vec!["10.0.0.2".into()];
        assert_eq!(differences(&file, &stored), vec!["hosts"]);
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    #[test]
    fn two_copies_of_a_group_differ_in_what_they_set() {
        let tenant = TenantId::nil();
        let a = fcp_core::pbx_groups::HuntGroupRecord::new(tenant, "5000", "Sales");
        let mut b = fcp_core::pbx_groups::HuntGroupRecord::new(tenant, "5000", "Sales");
        assert!(record_differences(&a, &b).is_empty(), "ids and times aside");
        b.members = vec!["1001".into()];
        b.skip_busy = true;
        assert_eq!(record_differences(&a, &b), ["members", "skip_busy"]);
    }

    #[test]
    fn two_copies_of_a_queue_differ_in_what_they_set() {
        let tenant = TenantId::nil();
        let a = QueueConfigRecord::new("sales".into(), "6000".into(), tenant);
        let mut b = QueueConfigRecord::new("sales".into(), "6000".into(), tenant);
        assert!(queue_differences(&a, &b).is_empty());
        b.strategy = "linear".into();
        b.options.callback_digit = Some("2".into());
        assert_eq!(
            queue_differences(&a, &b),
            ["options.callback_digit", "strategy"]
        );
    }
}

async fn move_header_rules(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::header_rules::{HmrRule, StoredHeaderRule};
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "header rules are kept in the database, which is not here".into(),
        )
    })?;
    let rules: Vec<HmrRule> = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    let mut names = std::collections::HashSet::new();
    for (i, rule) in rules.iter().enumerate() {
        crate::v1::header_rules::check(rule, &format!("{kind}'s {key}[{i}]"))
            .map_err(ApiError::BadRequest)?;
        if !names.insert(rule.name.as_str()) {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: two rules are named {:?}",
                rule.name
            )));
        }
    }
    let have = storage
        .list_header_rules()
        .await
        .map_err(|e| ApiError::Internal(format!("header rules: {e}")))?;
    let mut lines = Vec::new();
    let mut fresh = Vec::new();
    for rule in rules {
        let what = format!("header rule {:?}", rule.name);
        match have.iter().find(|h| h.rule.name == rule.name) {
            Some(h) => {
                let differs = record_differences(&h.rule, &rule);
                let mut line = format!("{what}: one was there; it stands");
                if !differs.is_empty() {
                    line.push_str(&format!(
                        ", and this node's differs in {} (settle it at System › Header Rules)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
            None => fresh.push((what, rule)),
        }
    }
    for (what, rule) in fresh {
        storage
            .put_header_rule(&StoredHeaderRule::new(rule))
            .await
            .map_err(|e| ApiError::Internal(format!("header rules: {e}")))?;
        lines.push(format!("{what}: moved to header_rules"));
    }
    Ok(lines)
}

async fn move_access_rules(
    state: &ApiState,
    node: &str,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::sign_in_security::{RuleAction, SourceRule, StoredRule};
    use fcp_sip::access_rules::{from_acl, AccessRule};
    use fcp_sip::edge::{AclAction, IpAcl};
    let store = state
        .storage
        .as_ref()
        .and_then(|s| s.sign_in_security_store())
        .ok_or_else(|| {
            ApiError::ServiceUnavailable(
                "access rules are kept in the database, which is not here".into(),
            )
        })?;
    let acl: IpAcl = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    acl.validate(&format!("{kind}'s {key}"))
        .map_err(ApiError::BadRequest)?;
    let mine = from_acl(&acl);
    let have: Vec<AccessRule> = store
        .list_source_rules()
        .await
        .map_err(|e| ApiError::Internal(format!("access rules: {e}")))?
        .into_iter()
        .filter(|r| r.service.as_deref() == Some(kind))
        .map(|r| AccessRule {
            network: r.rule.network,
            action: match r.rule.action {
                RuleAction::Allow => AclAction::Allow,
                RuleAction::Deny => AclAction::Deny,
            },
        })
        .collect();
    let what = format!("access rules for {kind}");
    if !have.is_empty() {
        let show = |r: &AccessRule| {
            format!(
                "{} {}",
                match r.action {
                    AclAction::Allow => "allow",
                    AclAction::Deny => "deny",
                },
                r.network
            )
        };
        let only_here: Vec<String> = mine
            .iter()
            .filter(|r| !have.contains(r))
            .map(show)
            .collect();
        let only_there: Vec<String> = have
            .iter()
            .filter(|r| !mine.contains(r))
            .map(show)
            .collect();
        if only_here.is_empty() && only_there.is_empty() {
            return Ok(vec![format!("{what}: the same list was there; it stands")]);
        }
        let mut line = format!("{what}: a list was there; it stands, and this node's differs");
        if !only_here.is_empty() {
            line.push_str(&format!(" — only in its file: {}", only_here.join(", ")));
        }
        if !only_there.is_empty() {
            line.push_str(&format!(" — only in the table: {}", only_there.join(", ")));
        }
        line.push_str(
            " (the node still refuses what its file's list refuses while the list stays in its \
             file; settle it at System › Sign-in security, then remove the list)",
        );
        return Ok(vec![line]);
    }
    if mine.is_empty() {
        return Ok(vec![format!(
            "{what}: the file's list refuses nobody; nothing to move"
        )]);
    }
    let now = fcp_core::sign_in_security::unix(std::time::SystemTime::now());
    // Each entry's description, where the translation kept it as written.
    let described = |rule: &AccessRule| {
        acl.rules
            .iter()
            .find(|e| {
                e.cidr.parse::<ipnetwork::IpNetwork>().is_ok_and(|n| {
                    n.network() == rule.network.network() && n.prefix() == rule.network.prefix()
                }) && e.action == rule.action
            })
            .and_then(|e| e.description.clone())
    };
    let rows: Vec<StoredRule> = mine
        .iter()
        .map(|r| StoredRule {
            id: uuid::Uuid::new_v4(),
            rule: SourceRule {
                network: r.network,
                action: match r.action {
                    AclAction::Allow => RuleAction::Allow,
                    AclAction::Deny => RuleAction::Deny,
                },
                expires_at: None,
            },
            note: Some(
                described(r)
                    .unwrap_or_else(|| format!("Moved from {node}'s {key}"))
                    .chars()
                    .take(500)
                    .collect(),
            ),
            created_by: Some(format!("node {node}")),
            created_at: now,
            service: Some(kind.to_string()),
        })
        .collect();
    store
        .add_source_rules(&rows)
        .await
        .map_err(|e| ApiError::Internal(format!("access rules: {e}")))?;
    crate::v1::sign_in_security::announce_access_rules(state, kind).await;
    Ok(vec![format!(
        "{what}: {} moved to sip_source_rules{}",
        rows.len(),
        if acl.default_action == AclAction::Deny {
            " (the default deny as a deny of 0.0.0.0/0 and ::/0)"
        } else {
            ""
        }
    )])
}

async fn move_siprec(
    state: &ApiState,
    table: Table,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::siprec::{RecordingServer, SelectiveRecordingRule, SiprecEntry, StoredSiprec};
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "SIPREC servers and rules are kept in the database, which is not here".into(),
        )
    })?;
    let unreadable =
        |e: serde_json::Error| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}"));
    let entries: Vec<SiprecEntry> = match table {
        Table::SiprecServers => serde_json::from_value::<Vec<RecordingServer>>(records.clone())
            .map_err(unreadable)?
            .into_iter()
            .map(SiprecEntry::Server)
            .collect(),
        _ => serde_json::from_value::<Vec<SelectiveRecordingRule>>(records.clone())
            .map_err(unreadable)?
            .into_iter()
            .map(SiprecEntry::Rule)
            .collect(),
    };
    let mut names = std::collections::HashSet::new();
    for (i, entry) in entries.iter().enumerate() {
        crate::v1::siprec::check(entry, &format!("{kind}'s {key}[{i}]"))
            .map_err(ApiError::BadRequest)?;
        if !names.insert(entry.name().to_string()) {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: two are named {:?}",
                entry.name()
            )));
        }
    }
    let have = storage
        .list_siprec()
        .await
        .map_err(|e| ApiError::Internal(format!("siprec: {e}")))?;
    let mut lines = Vec::new();
    let mut fresh = Vec::new();
    for entry in entries {
        let what = format!("SIPREC {} {:?}", entry.kind(), entry.name());
        match have
            .iter()
            .find(|h| h.entry.kind() == entry.kind() && h.entry.name() == entry.name())
        {
            Some(h) => {
                let differs = match (&h.entry, &entry) {
                    (SiprecEntry::Server(a), SiprecEntry::Server(b)) => record_differences(a, b),
                    (SiprecEntry::Rule(a), SiprecEntry::Rule(b)) => record_differences(a, b),
                    _ => Vec::new(),
                };
                let mut line = format!("{what}: one was there; it stands");
                if !differs.is_empty() {
                    line.push_str(&format!(
                        ", and this node's differs in {} (settle it at System › SIPREC)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
            None => fresh.push((what, entry)),
        }
    }
    for (what, entry) in fresh {
        storage
            .put_siprec(&StoredSiprec::new(entry))
            .await
            .map_err(|e| ApiError::Internal(format!("siprec: {e}")))?;
        lines.push(format!("{what}: moved to siprec"));
    }
    Ok(lines)
}

/// The entries of `[push] apns`, `fcm` or `relay` as rows: each with its
/// secret, as the node read it.
fn push_entries(
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<(fcp_core::push::PushAppEntry, Option<String>)>, ApiError> {
    use fcp_core::push::{ApnsConfig, FcmConfig, PushAppEntry, PushRelayConfig};
    let bad = |e: String| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}"));
    let unread = |field: &str, path: &str| {
        ApiError::BadRequest(format!(
            "{kind}'s `{key}`: the node could not read its {field} {path:?}; \
             put the file where the node reads it, or move the app at System › Push apps"
        ))
    };
    let entries = match key {
        "push.apns" => serde_json::from_value::<Vec<ApnsConfig>>(records.clone())
            .map_err(|e| bad(e.to_string()))?
            .into_iter()
            .map(|a| {
                if let (None, Some(path)) = (&a.key, &a.key_file) {
                    return Err(unread("key_file", path));
                }
                Ok((
                    PushAppEntry::Apns {
                        team_id: a.team_id,
                        key_id: a.key_id,
                        topics: a.topics,
                        sandbox: a.sandbox,
                        endpoint: a.endpoint,
                    },
                    a.key,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?,
        "push.fcm" => serde_json::from_value::<Vec<FcmConfig>>(records.clone())
            .map_err(|e| bad(e.to_string()))?
            .into_iter()
            .map(|f| {
                if let (None, Some(path)) = (&f.service_account, &f.service_account_file) {
                    return Err(unread("service_account_file", path));
                }
                Ok((
                    PushAppEntry::Fcm {
                        project_id: f.project_id,
                        endpoint: f.endpoint,
                    },
                    f.service_account,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?,
        "push.relay" => {
            let r: PushRelayConfig =
                serde_json::from_value(records.clone()).map_err(|e| bad(e.to_string()))?;
            vec![(PushAppEntry::Relay { url: r.url }, r.token)]
        }
        other => return Err(bad(format!("{other} is not a push group"))),
    };
    let mut names = std::collections::HashSet::new();
    for (entry, secret) in &entries {
        entry
            .validate(secret.is_some())
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s {key}: {e}")))?;
        if !names.insert(entry.app_id().to_string()) {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: two entries name {:?}",
                entry.app_id()
            )));
        }
    }
    Ok(entries)
}

async fn move_push_apps(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::push::PushApp;
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("push apps are kept in the database, which is not here".into())
    })?;
    let entries = push_entries(kind, key, records)?;
    let have = storage
        .list_push_apps()
        .await
        .map_err(|e| ApiError::Internal(format!("push apps: {e}")))?;
    let mut lines = Vec::new();
    let mut fresh = Vec::new();
    for (entry, secret) in entries {
        let what = format!("push app {} {:?}", entry.provider(), entry.app_id());
        match have
            .iter()
            .find(|h| h.entry.provider() == entry.provider() && h.entry.app_id() == entry.app_id())
        {
            Some(h) => {
                let mut differs = record_differences(&h.entry, &entry);
                if h.secret != secret {
                    differs.push("secret".into());
                }
                let mut line = format!("{what}: one was there; it stands");
                if !differs.is_empty() {
                    line.push_str(&format!(
                        ", and this node's differs in {} (settle it at System › Push apps)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
            None => fresh.push((what, PushApp::new(entry, secret))),
        }
    }
    for (what, app) in fresh {
        storage
            .put_push_app(&app)
            .await
            .map_err(|e| ApiError::Internal(format!("push apps: {e}")))?;
        lines.push(format!("{what}: moved to push_apps"));
    }
    Ok(lines)
}

/// `[[tts.providers]]` or `[stt.providers]` as platform providers, each
/// read as the TTS server reads it.
pub(crate) fn speech_entries(
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<fcp_core::speech::PlatformSpeechProvider>, ApiError> {
    use fcp_core::speech::{PlatformSpeechProvider, SpeechPurpose};
    let bad = |e: String| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}"));
    let mut out = Vec::new();
    match key {
        "tts.providers" => {
            let items = records.as_array().ok_or_else(|| bad("not a list".into()))?;
            for (i, item) in items.iter().enumerate() {
                let entry = check_speech_entry(SpeechPurpose::Tts, None, item)
                    .map_err(|e| bad(format!("[{i}]: {e}")))?;
                let mut entry = entry;
                let name = entry
                    .remove("name")
                    .and_then(|n| n.as_str().map(str::to_string))
                    .unwrap_or_default();
                if out.iter().any(|p: &PlatformSpeechProvider| p.name == name) {
                    return Err(bad(format!("two providers are named {name:?}")));
                }
                out.push(PlatformSpeechProvider::new(SpeechPurpose::Tts, name, entry));
            }
        }
        "stt.providers" => {
            let items = records
                .as_object()
                .ok_or_else(|| bad("not a table".into()))?;
            for (name, item) in items {
                let entry = check_speech_entry(SpeechPurpose::Stt, Some(name), item)
                    .map_err(|e| bad(format!("{name}: {e}")))?;
                out.push(PlatformSpeechProvider::new(
                    SpeechPurpose::Stt,
                    name.clone(),
                    entry,
                ));
            }
        }
        other => return Err(bad(format!("{other} is not a speech group"))),
    }
    Ok(out)
}

/// A platform provider's entry checked as the TTS server reads it: a
/// `[[tts.providers]]` table (with its `name`, unless `name` is given) or a
/// `[stt.providers.<name>]` one; the entry as it reads back, without
/// defaults added.
pub(crate) fn check_speech_entry(
    purpose: fcp_core::speech::SpeechPurpose,
    name: Option<&str>,
    item: &Value,
) -> Result<serde_json::Map<String, Value>, String> {
    use fcp_core::speech::SpeechPurpose;
    let mut entry = item
        .as_object()
        .cloned()
        .ok_or_else(|| "not a table".to_string())?;
    match purpose {
        SpeechPurpose::Tts => {
            let mut whole = entry.clone();
            if let Some(name) = name {
                whole.insert("name".into(), Value::String(name.to_string()));
            }
            let read: fcp_settings::tts::ProviderEntry =
                serde_json::from_value(Value::Object(whole)).map_err(|e| e.to_string())?;
            if read.name.trim().is_empty() {
                return Err("its name is empty".into());
            }
            if !TTS_TYPES.contains(&read.provider_type.as_str()) {
                return Err(format!(
                    "type {:?} is none of {}",
                    read.provider_type,
                    TTS_TYPES.join(", ")
                ));
            }
            if name.is_none() {
                entry.insert("name".into(), Value::String(read.name.trim().to_string()));
            }
        }
        SpeechPurpose::Stt => {
            if name.is_some_and(|n| n.trim().is_empty()) {
                return Err("its name is empty".into());
            }
            serde_json::from_value::<fcp_media::stt::SttProviderConfig>(Value::Object(
                entry.clone(),
            ))
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(entry)
}

/// What `[[tts.providers]]`' `type` may be, as the TTS server builds them.
pub(crate) const TTS_TYPES: &[&str] = &[
    "piper",
    "local",
    "kokoro",
    "openai",
    "google_cloud",
    "elevenlabs",
    "azure",
    "aws_polly",
];

async fn move_speech_providers(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    let store = state
        .storage
        .as_ref()
        .and_then(|s| s.speech_account_store())
        .ok_or_else(|| {
            ApiError::ServiceUnavailable(
                "speech providers are kept in the database, which is not here".into(),
            )
        })?;
    let providers = speech_entries(kind, key, records)?;
    let have = store
        .list_platform_speech_providers()
        .await
        .map_err(|e| ApiError::Internal(format!("speech providers: {e}")))?;
    let mut lines = Vec::new();
    let mut fresh = Vec::new();
    for p in providers {
        let what = format!("{} provider {:?}", p.purpose.as_str(), p.name);
        match have
            .iter()
            .find(|h| h.purpose == p.purpose && h.name == p.name)
        {
            Some(h) => {
                let mut differs = record_differences(&h.public_entry(), &p.public_entry());
                if h.secrets_set() != p.secrets_set()
                    || fcp_core::speech::PLATFORM_SECRET_FIELDS
                        .iter()
                        .any(|f| h.entry.get(*f) != p.entry.get(*f))
                {
                    differs.push("secrets".into());
                }
                let mut line = format!("{what}: one was there; it stands");
                if !differs.is_empty() {
                    line.push_str(&format!(
                        ", and this node's differs in {} (settle it at System › Speech)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
            None => fresh.push((what, p)),
        }
    }
    for (what, p) in fresh {
        store
            .put_platform_speech_provider(&p)
            .await
            .map_err(|e| ApiError::Internal(format!("speech providers: {e}")))?;
        lines.push(format!("{what}: moved to speech_accounts"));
    }
    Ok(lines)
}

/// A webhook as a call manager's `[events] webhooks` sets it.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileWebhook {
    url: String,
    #[serde(default)]
    event_types: Vec<String>,
    #[serde(default)]
    secret: Option<String>,
}

async fn move_platform_webhooks(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::platform_webhook::PlatformWebhook;
    use fcp_core::storage::WebhookStore;
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "platform webhooks are kept in the database, which is not here".into(),
        )
    })?;
    let file: Vec<FileWebhook> = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    // Every one checked before any is written.
    let mut incoming: Vec<PlatformWebhook> = Vec::new();
    for (i, hook) in file.into_iter().enumerate() {
        let mut webhook = PlatformWebhook::new(hook.url.trim());
        webhook.events = PlatformWebhook::categories(&hook.event_types)
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s {key}[{i}]: {e}")))?;
        webhook.secret = hook.secret.filter(|s| !s.is_empty());
        webhook
            .validate()
            .map_err(|e| ApiError::BadRequest(format!("{kind}'s {key}[{i}]: {e}")))?;
        if incoming.iter().any(|w| w.url == webhook.url) {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: two post to {}",
                webhook.url
            )));
        }
        incoming.push(webhook);
    }
    let have = storage
        .list_platform_webhooks()
        .await
        .map_err(storage_error)?;
    let mut lines = Vec::new();
    let mut fresh = Vec::new();
    for webhook in incoming {
        let what = format!("webhook {}", webhook.url);
        match have.iter().find(|h| h.url == webhook.url) {
            Some(h) => {
                let mut differs = Vec::new();
                let sorted = |e: &[String]| {
                    let mut e = e.to_vec();
                    e.sort();
                    e
                };
                if sorted(&h.events) != sorted(&webhook.events) {
                    differs.push("events".to_string());
                }
                // Named, never shown.
                if h.secret != webhook.secret {
                    differs.push("secret".to_string());
                }
                let mut line = format!("{what}: one was there; it stands");
                if !differs.is_empty() {
                    line.push_str(&format!(
                        ", and this node's differs in {} (settle it at System › Platform \
                         Webhooks)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
            None => fresh.push((what, webhook)),
        }
    }
    let changed = !fresh.is_empty();
    for (what, webhook) in fresh {
        storage
            .put_platform_webhook(&webhook)
            .await
            .map_err(storage_error)?;
        lines.push(format!(
            "{what}: moved to webhook_endpoints, as the platform's"
        ));
    }
    if changed {
        crate::v1::platform_webhooks::announce(state, "moved").await;
    }
    Ok(lines)
}

/// A route as an SBC's `[core.lcr] routes` sets it.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileLcrRoute {
    prefix: String,
    trunk_name: String,
    cost_per_minute: f64,
    #[serde(default = "default_lcr_priority")]
    priority: u32,
    #[serde(default = "default_true")]
    enabled: bool,
}

fn default_lcr_priority() -> u32 {
    fcp_core::lcr_route::DEFAULT_LCR_PRIORITY
}

fn default_true() -> bool {
    true
}

async fn move_lcr_routes(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::LcrRoute;
    use std::str::FromStr;
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "least-cost routes are kept in the database, which is not here".into(),
        )
    })?;
    let file: Vec<FileLcrRoute> = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    // A route names its trunk by name, as the node's trunks were named; the
    // table names it by id. The node's own trunks moved before this, at the
    // same start.
    let platform: Vec<Trunk> = storage
        .list_all_trunks()
        .await
        .map_err(storage_error)?
        .into_iter()
        .filter(|t| t.tenant_id.is_none() && t.site_id.is_none() && !t.is_link_peer())
        .collect();
    let mut incoming: Vec<LcrRoute> = Vec::new();
    for (i, r) in file.into_iter().enumerate() {
        let at = format!("{kind}'s {key}[{i}]");
        let trunk = platform
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(r.trunk_name.trim()))
            .ok_or_else(|| {
                ApiError::BadRequest(format!(
                    "{at}: trunk_name {:?} is none of the platform's trunks",
                    r.trunk_name
                ))
            })?;
        let cost = fcp_core::billing::Decimal::from_str(&r.cost_per_minute.to_string())
            .map_err(|e| ApiError::BadRequest(format!("{at}: cost_per_minute: {e}")))?;
        let mut route = LcrRoute::platform(r.prefix.trim(), trunk.trunk_id(), cost);
        route.priority = r.priority;
        route.enabled = r.enabled;
        route
            .validate()
            .map_err(|e| ApiError::BadRequest(format!("{at}: {e}")))?;
        if incoming
            .iter()
            .any(|x| x.prefix == route.prefix && x.trunk_id == route.trunk_id)
        {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: two price {:?} on trunk {:?}",
                route.prefix, trunk.name
            )));
        }
        incoming.push(route);
    }
    let have: Vec<LcrRoute> = storage
        .list_all_lcr_routes()
        .await
        .map_err(storage_error)?
        .into_iter()
        .filter(|r| r.tenant_id.is_none())
        .collect();
    let mut lines = Vec::new();
    let mut fresh = Vec::new();
    for route in incoming {
        let what = format!("route {} on {}", route.prefix, route.trunk_id);
        match have
            .iter()
            .find(|h| h.prefix == route.prefix && h.trunk_id == route.trunk_id)
        {
            Some(h) => {
                let mut differs = Vec::new();
                if h.cost_per_minute.normalize() != route.cost_per_minute.normalize() {
                    differs.push("cost_per_minute");
                }
                if h.priority != route.priority {
                    differs.push("priority");
                }
                if h.enabled != route.enabled {
                    differs.push("enabled");
                }
                let mut line = format!("{what}: one was there; it stands");
                if !differs.is_empty() {
                    line.push_str(&format!(
                        ", and this node's differs in {} (settle it at System › Platform \
                         LCR Routes)",
                        differs.join(", ")
                    ));
                }
                lines.push(line);
            }
            None => fresh.push((what, route)),
        }
    }
    let changed = !fresh.is_empty();
    for (what, route) in fresh {
        storage.put_lcr_route(route).await.map_err(storage_error)?;
        lines.push(format!("{what}: moved to lcr_routes, as the platform's"));
    }
    if changed {
        let _ = state
            .event_bus
            .publish(fcp_events::PlatformEvent::System(
                fcp_events::SystemEvent::ConfigChanged {
                    entity_type: "lcr_route".to_string(),
                    entity_id: "moved".to_string(),
                    tenant_id: TenantId::nil(),
                    timestamp: std::time::SystemTime::now(),
                },
            ))
            .await;
    }
    Ok(lines)
}

/// A file route's number as E.164: `+` and digits, or seven digits or more
/// given their `+`. None for an extension or a name.
fn route_e164(did: &str) -> Option<String> {
    let did = did.trim();
    let digits = did.strip_prefix('+').unwrap_or(did);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if !did.starts_with('+') && digits.len() < 7 {
        return None;
    }
    Some(format!("+{digits}"))
}

/// A number's destination as a route sets it.
struct Destination {
    e164: String,
    tenant: TenantId,
    binding_type: fcp_core::BindingType,
    owner: Option<fcp_core::UserId>,
    flow_id: Option<String>,
}

impl Destination {
    fn describe(&self) -> String {
        match (&self.flow_id, &self.owner) {
            (Some(flow), _) => format!("{} → flow {flow}", self.binding_type),
            (None, Some(owner)) => format!("{} of {owner}", self.binding_type),
            _ => self.binding_type.to_string(),
        }
    }
}

/// What a route needs done: nothing (the binding there stands), or the
/// number bound, made first when there is none.
enum Planned {
    Stands(String),
    Bind {
        number: Option<Box<fcp_core::PhoneNumber>>,
        destination: Destination,
    },
}

/// The number of `dest` and its binding: one already there stands, its
/// differences named.
async fn plan_destination(
    storage: &fcp_core::DynStorage,
    at: &str,
    dest: Destination,
) -> Result<Planned, ApiError> {
    use fcp_core::storage::{LineBindingStore, PhoneNumberStore};
    let number = storage
        .get_phone_number_by_e164(&dest.e164)
        .await
        .map_err(storage_error)?;
    let Some(number) = number else {
        return Ok(Planned::Bind {
            number: None,
            destination: dest,
        });
    };
    if number.tenant_id != dest.tenant {
        return Err(ApiError::BadRequest(format!(
            "{at}: {} is tenant {}'s, and its destination tenant {}'s",
            dest.e164, number.tenant_id, dest.tenant
        )));
    }
    let bound = storage
        .get_line_binding_by_phone_number(&number.id)
        .await
        .map_err(storage_error)?;
    let Some(bound) = bound else {
        return Ok(Planned::Bind {
            number: Some(Box::new(number)),
            destination: dest,
        });
    };
    let same = bound.binding_type == dest.binding_type
        && match &dest.flow_id {
            Some(flow) => bound.flow_id.as_deref() == Some(flow.as_str()),
            None => bound.owner_user_id == dest.owner,
        };
    let mut line = format!("number {}: bound already; it stands", dest.e164);
    if !same {
        let there = Destination {
            e164: dest.e164.clone(),
            tenant: bound.tenant_id,
            binding_type: bound.binding_type,
            owner: bound.owner_user_id,
            flow_id: bound.flow_id.clone(),
        };
        line.push_str(&format!(
            ", and this node's differs: it is {}, the file sent it to {} (settle it at Phone \
             Numbers)",
            there.describe(),
            dest.describe()
        ));
    }
    Ok(Planned::Stands(line))
}

/// Each planned destination written: the number made (active) where there
/// was none, then its binding.
async fn write_destinations(
    storage: &fcp_core::DynStorage,
    planned: Vec<Planned>,
    lines: &mut Vec<String>,
) -> Result<(), ApiError> {
    use fcp_core::storage::{LineBindingStore, PhoneNumberStore};
    for p in planned {
        let (number, dest) = match p {
            Planned::Stands(line) => {
                lines.push(line);
                continue;
            }
            Planned::Bind {
                number,
                destination,
            } => (number, destination),
        };
        let (number, made) = match number {
            Some(number) => (*number, false),
            None => {
                let mut number = fcp_core::PhoneNumber::new(dest.e164.clone(), dest.tenant)
                    .map_err(|e| ApiError::BadRequest(format!("{}: {e}", dest.e164)))?;
                number.state = fcp_core::NumberState::Active;
                number.activated_at = Some(std::time::SystemTime::now());
                storage
                    .put_phone_number(number.clone())
                    .await
                    .map_err(storage_error)?;
                (number, true)
            }
        };
        let mut binding =
            fcp_core::LineBinding::new(number.id, dest.owner, dest.binding_type, dest.tenant);
        binding.flow_id = dest.flow_id.clone();
        storage
            .put_line_binding(binding)
            .await
            .map_err(storage_error)?;
        crate::v1::line_bindings::number_follows_its_bindings(storage, &number.id).await?;
        lines.push(format!(
            "number {}: {}bound as {}, in tenant {}",
            dest.e164,
            if made { "made and " } else { "" },
            dest.describe(),
            dest.tenant
        ));
    }
    Ok(())
}

/// A route as an IVR's `[flows] routes` sets it.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFlowRoute {
    did: String,
    flow_id: String,
}

async fn move_flow_routes(
    state: &ApiState,
    store: &dyn SettingsStore,
    input: &ImportRequest,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::storage::PhoneNumberStore;
    use std::str::FromStr;
    let kind = input.service.as_str();
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "numbers' destinations are kept in the database, which is not here".into(),
        )
    })?;
    let flows = state.flow_store.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("flows are kept in the database, which is not here".into())
    })?;
    let file: Vec<FileFlowRoute> = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    let node_tenant = node_tenant(store, input).await?;
    // Every one checked before any is written.
    let mut seen: Vec<String> = Vec::new();
    let mut planned = Vec::new();
    // Flows without a tenant, given the tenant of the number they answer.
    let mut adopted: Vec<(String, TenantId)> = Vec::new();
    for (i, r) in file.iter().enumerate() {
        let at = format!("{kind}'s {key}[{i}]");
        let e164 = route_e164(&r.did).ok_or_else(|| {
            ApiError::BadRequest(format!(
                "{at}: {:?} is not a phone number: a number's destination is kept on the number \
                 (E.164)",
                r.did
            ))
        })?;
        if seen.contains(&e164) {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: two route {e164}"
            )));
        }
        seen.push(e164.clone());
        let flow_id = r.flow_id.trim().to_string();
        let flow = flows
            .get_flow(&flow_id)
            .await
            .map_err(|e| ApiError::Internal(format!("flows: {e}")))?
            .ok_or_else(|| ApiError::BadRequest(format!("{at}: names no flow {flow_id:?}")))?;
        let number_tenant = storage
            .get_phone_number_by_e164(&e164)
            .await
            .map_err(storage_error)?
            .map(|n| n.tenant_id);
        let given = adopted.iter().find(|(f, _)| *f == flow_id).map(|(_, t)| *t);
        let tenant = match (flow.tenant_id.as_deref(), given) {
            (Some(t), _) => TenantId::from_str(t).map_err(|e| {
                ApiError::BadRequest(format!("{at}: flow {flow_id}'s tenant {t:?}: {e}"))
            })?,
            (None, Some(t)) => t,
            (None, None) => {
                let t = number_tenant.unwrap_or(node_tenant);
                adopted.push((flow_id.clone(), t));
                t
            }
        };
        planned.push(
            plan_destination(
                storage,
                &at,
                Destination {
                    e164,
                    tenant,
                    binding_type: fcp_core::BindingType::Ivr,
                    owner: None,
                    flow_id: Some(flow_id),
                },
            )
            .await?,
        );
    }
    let mut lines = Vec::new();
    for (flow_id, tenant) in adopted {
        flows
            .assign_flow_tenant(&flow_id, &tenant.to_string())
            .await
            .map_err(|e| ApiError::Internal(format!("flows: {e}")))?;
        lines.push(format!(
            "flow {flow_id}: had no tenant; given tenant {tenant}, its number's"
        ));
    }
    write_destinations(storage, planned, &mut lines).await?;
    Ok(lines)
}

/// A route as a voicemail server's `[voicemail] routes` sets it.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileVoicemailRoute {
    did: String,
    mailbox_id: String,
}

async fn move_voicemail_routes(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    use fcp_core::storage::{CredentialStore, LineBindingStore, PhoneNumberStore, VoicemailStore};
    let storage = state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "numbers' destinations are kept in the database, which is not here".into(),
        )
    })?;
    let file: Vec<FileVoicemailRoute> = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    let mut seen: Vec<String> = Vec::new();
    let mut planned = Vec::new();
    for (i, r) in file.iter().enumerate() {
        let at = format!("{kind}'s {key}[{i}]");
        let did = r.did.trim().to_string();
        if did.is_empty() || seen.contains(&did) {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: {did:?} is routed twice, or is empty"
            )));
        }
        seen.push(did.clone());
        let mailbox = storage
            .get_mailbox(r.mailbox_id.trim())
            .await
            .map_err(storage_error)?
            .ok_or_else(|| {
                ApiError::BadRequest(format!("{at}: names no mailbox {:?}", r.mailbox_id))
            })?;
        // The names the voicemail server routes the mailbox by already.
        let mut names = vec![mailbox.id.clone(), mailbox.extension.clone()];
        if let Ok(Some(user)) = storage.get_user_by_id(&mailbox.user_id).await {
            names.push(user.sip_name().to_string());
            names.extend(user.extension.clone());
        }
        if let Some(line) = &mailbox.line_binding_id {
            if let Ok(Some(lb)) = storage.get_line_binding(line).await {
                if let Ok(Some(pn)) = storage.get_phone_number(&lb.phone_number_id).await {
                    names.extend(pn.e164.strip_prefix('+').map(str::to_string));
                    names.push(pn.e164);
                }
            }
        }
        if names.iter().any(|n| !n.is_empty() && *n == did) {
            planned.push(Planned::Stands(format!(
                "{did}: mailbox {} answers it already; nothing to move",
                mailbox.id
            )));
            continue;
        }
        let e164 = route_e164(&did).ok_or_else(|| {
            ApiError::BadRequest(format!(
                "{at}: {did:?} is neither a phone number (E.164) nor a name mailbox {} answers by",
                mailbox.id
            ))
        })?;
        if seen
            .iter()
            .filter(|d| route_e164(d).as_deref() == Some(&e164))
            .count()
            > 1
        {
            return Err(ApiError::BadRequest(format!(
                "{kind}'s {key}: two route {e164}"
            )));
        }
        // A `voicemail` number names a person, and the server finds their
        // mailbox.
        let owners = storage
            .get_mailbox_by_user(&mailbox.user_id)
            .await
            .map_err(storage_error)?;
        if owners.as_ref().map(|m| m.id.as_str()) != Some(mailbox.id.as_str()) {
            return Err(ApiError::BadRequest(format!(
                "{at}: mailbox {} is not its owner's mailbox, which a number's destination names",
                mailbox.id
            )));
        }
        planned.push(
            plan_destination(
                storage,
                &at,
                Destination {
                    e164,
                    tenant: mailbox.tenant_id,
                    binding_type: fcp_core::BindingType::Voicemail,
                    owner: Some(mailbox.user_id),
                    flow_id: None,
                },
            )
            .await?,
        );
    }
    let mut lines = Vec::new();
    write_destinations(storage, planned, &mut lines).await?;
    Ok(lines)
}

async fn move_emergency_numbers(
    state: &ApiState,
    kind: &str,
    key: &str,
    records: &Value,
) -> Result<Vec<String>, ApiError> {
    let store = state
        .storage
        .as_ref()
        .and_then(|s| s.emergency_store())
        .ok_or_else(|| {
            ApiError::ServiceUnavailable(
                "emergency configurations are kept in the database, which is not here".into(),
            )
        })?;
    let file: Vec<String> = serde_json::from_value(records.clone())
        .map_err(|e| ApiError::BadRequest(format!("{kind}'s `{key}` does not read: {e}")))?;
    let pick = |l: &fcp_core::e911::EmergencyNumberLists| -> Vec<String> {
        match key.rsplit('.').next() {
            Some("test_numbers") => l.test_numbers.clone(),
            Some("dial_prefixes") => l.dial_prefixes.clone(),
            _ => l.emergency_numbers.clone(),
        }
    };
    let tenants = store
        .list_emergency_number_lists()
        .await
        .map_err(|e| ApiError::Internal(format!("emergency configurations: {e}")))?;
    let defaults = pick(&fcp_core::e911::EmergencyNumberLists::defaults());
    let mut lines = Vec::new();
    let mut missing = Vec::new();
    for entry in file.iter().map(|e| e.trim()).filter(|e| !e.is_empty()) {
        let holders: Vec<String> = tenants
            .iter()
            .filter(|(_, l)| pick(l).iter().any(|n| n == entry))
            .map(|(t, _)| t.to_string())
            .collect();
        if defaults.iter().any(|n| n == entry) {
            lines.push(format!("{entry}: the platform's default; nothing to move"));
        } else if !holders.is_empty() {
            lines.push(format!(
                "{entry}: held by the emergency configuration of {}; nothing to move",
                holders.join(", ")
            ));
        } else {
            missing.push(entry.to_string());
        }
    }
    if !missing.is_empty() {
        return Err(ApiError::BadRequest(format!(
            "{kind}'s {key}: {} in no tenant's emergency configuration: give it to the tenants \
             that dial it (Emergency › Configuration), or take it out of the file",
            missing.join(", ")
        )));
    }
    Ok(lines)
}
