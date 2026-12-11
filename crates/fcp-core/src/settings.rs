//! The settings store (`docs/CONFIGURATION_IN_DATABASE.md` §2.2, §2.4, C2a):
//! one row per key and layer, every change kept by key.
//!
//! A key is the catalog's key within its service (`fcp_settings`), as the
//! service's file writes it: `b2bua.session_timer.enabled`. Where it is set:
//!
//! - **platform**: one value for the whole deployment. The row names no
//!   service: a platform setting applies to every service whose catalog has
//!   the same key as a platform setting (`events.auth_token` is the call
//!   manager's, the conference server's and four others'), so the value is
//!   written once.
//! - **service**: every node of a kind; the row's target and service are
//!   the kind (`call-manager`).
//! - **node**: one node, by its id; the row names the node's kind as its
//!   service.
//!
//! A change is a set of keys saved together. It takes one number from the
//! global version sequence, which is both every row's `version` and the
//! history's `change_id`, so "has anything changed since N" is one
//! comparison, deletions included.
//!
//! Nothing here applies a value to a node: delivery is C3.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// Where a value is set, from lowest to highest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// One value for the whole deployment.
    Platform,
    /// Every node of a kind.
    Service,
    /// One node.
    Node,
}

impl Layer {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Platform => "platform",
            Self::Service => "service",
            Self::Node => "node",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "platform" => Some(Self::Platform),
            "service" => Some(Self::Service),
            "node" => Some(Self::Node),
            _ => None,
        }
    }
}

/// One row's place: its layer, its target (empty for the platform, the
/// kind, or the node's id), the service it is for (empty for the
/// platform) and the key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SettingAddress {
    pub layer: Layer,
    pub target: String,
    pub service: String,
    pub key: String,
}

impl SettingAddress {
    pub fn platform(key: &str) -> Self {
        Self {
            layer: Layer::Platform,
            target: String::new(),
            service: String::new(),
            key: key.to_string(),
        }
    }

    pub fn service(kind: &str, key: &str) -> Self {
        Self {
            layer: Layer::Service,
            target: kind.to_string(),
            service: kind.to_string(),
            key: key.to_string(),
        }
    }

    pub fn node(kind: &str, node: &str, key: &str) -> Self {
        Self {
            layer: Layer::Node,
            target: node.to_string(),
            service: kind.to_string(),
            key: key.to_string(),
        }
    }

    /// Checked: the platform names no target or service, a service layer's
    /// target is its kind, and a node layer names both.
    pub fn check(&self) -> Result<(), String> {
        let ok = match self.layer {
            Layer::Platform => self.target.is_empty() && self.service.is_empty(),
            Layer::Service => !self.service.is_empty() && self.target == self.service,
            Layer::Node => !self.service.is_empty() && !self.target.is_empty(),
        };
        if self.key.is_empty() {
            return Err("a setting needs a key".into());
        }
        if ok {
            Ok(())
        } else {
            Err(format!(
                "{}: a platform value names no target or service, a service value's \
                 target is its kind, and a node value names its node and its kind",
                self.label()
            ))
        }
    }

    /// How a message names it: `platform:events.auth_token`,
    /// `service call-manager:b2bua.x`, `node cm-2 (call-manager):sip.public_ip`.
    pub fn label(&self) -> String {
        match self.layer {
            Layer::Platform => format!("platform:{}", self.key),
            Layer::Service => format!("service {}:{}", self.service, self.key),
            Layer::Node => format!("node {} ({}):{}", self.target, self.service, self.key),
        }
    }
}

/// A value as kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum SettingValue {
    /// A plain value.
    Value(serde_json::Value),
    /// A secret's value, opened: sealed at rest, never returned by the API.
    Secret(serde_json::Value),
    /// A secret kept sealed, not opened for this read.
    Sealed,
    /// A secret named in a secret manager (`gcp-sm://…`, `aws-sm://…`),
    /// resolved where it is used (`docs/KEY_MANAGEMENT.md` §3.4).
    Reference(String),
}

impl SettingValue {
    pub fn is_secret(&self) -> bool {
        !matches!(self, Self::Value(_))
    }

    /// The value as resolution and validation take it: a secret's opened
    /// value, a reference's text. `None` for one kept sealed.
    pub fn resolved(&self) -> Option<serde_json::Value> {
        match self {
            Self::Value(v) | Self::Secret(v) => Some(v.clone()),
            Self::Reference(r) => Some(serde_json::Value::String(r.clone())),
            Self::Sealed => None,
        }
    }
}

/// A row of `settings`.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSetting {
    pub address: SettingAddress,
    pub value: SettingValue,
    /// The change that last wrote it.
    pub version: i64,
    pub updated_by: String,
    pub updated_at: SystemTime,
}

/// One key of a change: its new value, or `None` to remove the row (back
/// to the layer below).
#[derive(Debug, Clone, PartialEq)]
pub struct SettingWrite {
    pub address: SettingAddress,
    pub value: Option<SettingValue>,
}

/// A change to save: every write in one transaction, under one version.
#[derive(Debug, Clone)]
pub struct NewSettingsChange {
    pub writes: Vec<SettingWrite>,
    /// The signed-in actor, never a request body's word.
    pub actor: String,
    /// The request's `X-Request-Id`, as the audit row has it.
    pub request_id: Option<String>,
    /// The change this one undoes, for a revert.
    pub reverts: Option<i64>,
}

/// One key of a saved change, as the history keeps it. A secret's values
/// are never kept, only whether it was set before and after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingHistoryEntry {
    pub address: SettingAddress,
    pub secret: bool,
    /// Whether the key was set at this layer before and after.
    pub old_set: bool,
    pub new_set: bool,
    /// Its values; `None` where it was not set, and always for a secret.
    pub old_value: Option<serde_json::Value>,
    pub new_value: Option<serde_json::Value>,
}

/// A saved change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsChange {
    /// The change's number, and the version every row it wrote carries.
    pub id: i64,
    pub actor: String,
    pub request_id: Option<String>,
    pub reverts: Option<i64>,
    pub at: SystemTime,
    pub entries: Vec<SettingHistoryEntry>,
}

/// Where an import saw a value that disagrees with the one in force
/// (`docs/CONFIGURATION_IN_DATABASE.md` §2.7, C2b).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConflictSeen {
    /// Where it was read: `the file of call-manager node cm-2`,
    /// `config_settings call-manager/b2bua`.
    pub source: String,
    /// The node whose file it is, when there is one.
    #[serde(default)]
    pub node: Option<String>,
    /// The value; never a secret's.
    #[serde(default)]
    pub value: Option<serde_json::Value>,
}

/// A conflict to record: the value that stands, and one seen.
#[derive(Debug, Clone, PartialEq)]
pub struct NewSettingsConflict {
    pub address: SettingAddress,
    pub secret: bool,
    /// The value in force; none for a secret.
    pub kept: Option<serde_json::Value>,
    pub seen: ConflictSeen,
}

/// An import's disagreement, open until an administrator settles it.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsConflict {
    pub id: i64,
    pub address: SettingAddress,
    pub secret: bool,
    /// The value in force when it was found; none for a secret.
    pub kept: Option<serde_json::Value>,
    /// Every other value seen, and where.
    pub seen: Vec<ConflictSeen>,
    pub open: bool,
    /// The import that found it.
    pub import_id: Option<i64>,
    pub found_at: SystemTime,
    pub settled_at: Option<SystemTime>,
    pub settled_by: Option<String>,
    /// `keep` (the value in force stands) or `value` (another was set).
    pub resolution: Option<String>,
    /// The change that set the value it was settled with.
    pub change_id: Option<i64>,
}

/// An import to save: its change (when it writes anything), its
/// conflicts and its report, in one transaction.
#[derive(Debug, Clone)]
pub struct NewSettingsImport {
    /// `file`, `export` or `config_settings`.
    pub source: String,
    pub kind: Option<String>,
    pub node: Option<String>,
    /// Saved at most once under this name: a second import with it saves
    /// nothing (the upgrade's import of `config_settings`).
    pub once: Option<String>,
    pub change: Option<NewSettingsChange>,
    pub conflicts: Vec<NewSettingsConflict>,
    /// What was imported and left out, as the API answered it.
    pub report: serde_json::Value,
    pub actor: String,
}

/// A saved import.
#[derive(Debug, Clone)]
pub struct SettingsImportRecord {
    pub id: i64,
    pub change: Option<SettingsChange>,
    /// The conflicts it opened or added a value to.
    pub conflicts: Vec<i64>,
}

/// Where the settings are kept.
#[async_trait]
pub trait SettingsStore: Send + Sync {
    /// Every row; secrets opened when `open_secrets`, else
    /// [`SettingValue::Sealed`] (references are always given).
    async fn list_settings(&self, open_secrets: bool) -> anyhow::Result<Vec<StoredSetting>>;

    /// The last change's number: 0 when nothing was ever saved.
    async fn settings_version(&self) -> anyhow::Result<i64>;

    /// Save a change: every write in one transaction under one new
    /// version, each kept in the history with its value before. A write
    /// that changes nothing is still recorded. Returns the change.
    async fn save_settings_change(
        &self,
        change: &NewSettingsChange,
    ) -> anyhow::Result<SettingsChange>;

    /// Changes, newest first, those before `before` when it is given.
    async fn list_settings_changes(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> anyhow::Result<Vec<SettingsChange>>;

    /// How many changes there are.
    async fn count_settings_changes(&self) -> anyhow::Result<u64>;

    async fn get_settings_change(&self, id: i64) -> anyhow::Result<Option<SettingsChange>>;

    /// The platform's own nodes the admin has seen (`service_instances`,
    /// sites' left out): each id with its beacon's kind (`call_manager`).
    async fn known_nodes(&self) -> anyhow::Result<Vec<(String, String)>>;

    /// One of the platform's own nodes as the admin last saw it
    /// (`service_instances`): up or down, and its last beacon, whose
    /// `settings` say what it runs on (C3b). `None` when never seen.
    async fn known_node(
        &self,
        _id: &str,
    ) -> anyhow::Result<Option<crate::service_registry::ServiceInstance>> {
        Ok(None)
    }

    /// Save an import (C2b): its change, its conflicts (a value added to
    /// an open conflict on the same key, else a new one) and its record,
    /// in one transaction. `None` when its `once` name was saved before.
    async fn save_settings_import(
        &self,
        import: &NewSettingsImport,
    ) -> anyhow::Result<Option<SettingsImportRecord>>;

    /// Whether an import was saved under this `once` name.
    async fn settings_import_done(&self, once: &str) -> anyhow::Result<bool>;

    /// Conflicts, newest first: the open ones alone, or every one.
    async fn list_settings_conflicts(
        &self,
        open_only: bool,
    ) -> anyhow::Result<Vec<SettingsConflict>>;

    async fn get_settings_conflict(&self, id: i64) -> anyhow::Result<Option<SettingsConflict>>;

    /// Mark an open conflict settled: `keep`, or `value` with the change
    /// that set it. `None` when there is no such open conflict.
    async fn settle_settings_conflict(
        &self,
        id: i64,
        actor: &str,
        resolution: &str,
        change_id: Option<i64>,
    ) -> anyhow::Result<Option<SettingsConflict>>;

    /// The SIP realm the stored digest hashes were made in, as the admin
    /// last recorded it (`fcp_api_core::sip_realm`); none before the first.
    async fn recorded_sip_realm(&self) -> anyhow::Result<Option<String>>;

    /// Record the realm the stored digest hashes are now made in.
    async fn record_sip_realm(&self, realm: &str) -> anyhow::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_says_where_it_is() {
        assert!(SettingAddress::platform("a.b").check().is_ok());
        assert!(SettingAddress::service("sbc", "a.b").check().is_ok());
        assert!(SettingAddress::node("sbc", "sbc-1", "a.b").check().is_ok());
        let mut wrong = SettingAddress::service("sbc", "a.b");
        wrong.target = "ivr".into();
        assert!(wrong.check().is_err());
        let mut wrong = SettingAddress::platform("a.b");
        wrong.service = "sbc".into();
        assert!(wrong.check().is_err());
        assert!(SettingAddress::platform("").check().is_err());
        assert_eq!(
            SettingAddress::node("sbc", "sbc-1", "a.b").label(),
            "node sbc-1 (sbc):a.b"
        );
        assert_eq!(Layer::parse("node"), Some(Layer::Node));
        assert_eq!(Layer::parse("nodes"), None);
    }

    #[test]
    fn a_secret_resolves_to_its_value_or_its_reference() {
        assert_eq!(
            SettingValue::Reference("gcp-sm://projects/p/secrets/s".into()).resolved(),
            Some(serde_json::json!("gcp-sm://projects/p/secrets/s"))
        );
        assert_eq!(SettingValue::Sealed.resolved(), None);
        assert!(SettingValue::Sealed.is_secret());
        assert!(!SettingValue::Value(serde_json::json!(1)).is_secret());
    }
}
