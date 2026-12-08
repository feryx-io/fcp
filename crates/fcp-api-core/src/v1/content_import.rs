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

use crate::error::ApiError;
use crate::state::ApiState;
use crate::v1::settings::internal;
use fcp_core::settings::{NewSettingsImport, SettingsStore};
use fcp_core::storage::TrunkStore;
use fcp_core::{TenantId, Trunk, TrunkId};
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
