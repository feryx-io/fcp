//! What a node runs with, from the store, its file and its pins
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.3, §2.5–§2.7, C3a).
//!
//! Pure: the admin's answer, the node's file and its pins in, the
//! configuration out, with what its file still sets (drift) and what waits
//! for a restart. [`crate::client`] fetches and applies; the admin answers
//! with [`Delivery`] from `GET /internal/v1/settings`.
//!
//! **How a configuration is made**, lowest to highest:
//! 1. the code's defaults (whatever a key not written deserializes to);
//! 2. the store's layers as the admin resolved them for the node
//!    (platform, service, node);
//! 3. the node's file: its bootstrap and content keys always — but content
//!    moved to a table (C9, [`crate::content`]) only until the node's move
//!    of it is recorded, after which it is drift as a store key is; its store
//!    keys only until the file has been imported (before that the file is
//!    what the node has always run on), and a value naming `${NAME}`
//!    always (the node resolves it: a pin). After the import a store key
//!    the file still sets is **drift**: reported, never applied (Q2);
//! 4. **pins**: the binary's environment overrides and command line
//!    (`FCP_<BIN>_*`), which always win (Q3).
//!
//! **Live and restart.** A process starts with what this makes. Later, a
//! store change is applied to the running process for keys marked `live`;
//! a `restart` key keeps the value the process started with and is
//! reported as pending until the next start.

use crate::catalog::{Apply, Service};
use crate::store::{store_keys, Source, StoreKey};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Where a node fetches its settings from the admin.
pub const FETCH_PATH: &str = "/internal/v1/settings";
/// Where a node's file is imported at its first start.
pub const IMPORT_PATH: &str = "/internal/v1/settings/import";
/// Where a node takes the SNMP destinations it sends its own traps to
/// (`docs/SNMP.md` §2.9, N3), by the same token.
pub const SNMP_PATH: &str = "/internal/v1/snmp/destinations";
/// Every tenant's emergency numbers together with the platform's defaults,
/// for a node serving every tenant with no database of its own (the WebRTC
/// gateway, `docs/CONFIGURATION_IN_DATABASE.md` C9f2), by the same token.
pub const EMERGENCY_NUMBERS_PATH: &str = "/internal/v1/emergency-numbers";
/// `FCP_SETTINGS=bootstrap-only` starts a node on its file and defaults
/// alone, ignoring the store (§2.8).
pub const MODE_ENV: &str = "FCP_SETTINGS";

/// How a node reaches the admin for its settings: bootstrap, read before
/// anything else and never stored (§2.3). Without `admin_url` a node runs
/// on its file alone, as before C3.
#[crate::section]
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeSettingsSection {
    /// The admin this node fetches its settings from (`http://admin:8080`).
    /// Unset, the node runs on its file alone and the store is not read.
    #[setting(bootstrap, format = "url")]
    #[serde(default)]
    pub admin_url: Option<String>,

    /// The token the admin asks of a node fetching its settings: the
    /// admin's `[settings] node_token`.
    #[setting(bootstrap, secret)]
    #[serde(default)]
    pub token: Option<String>,

    /// Where the node keeps the settings it last applied, to start on when
    /// the admin cannot be reached (mode 600; it holds the secrets the node
    /// needs). Unset, `<node id>.settings.json` beside the node's
    /// configuration file, else in the working directory.
    #[setting(bootstrap, format = "path")]
    #[serde(default)]
    pub cache_file: Option<String>,

    /// A file of this service's settings imported with the node's own at
    /// its first start: the settings a deployment ships (the compose
    /// stack's), so the node's file holds only its bootstrap. Read for that
    /// import alone, so nothing in it is drift; the node's own file wins
    /// where both set a key. A relative path is beside the node's file.
    #[setting(bootstrap, format = "path")]
    #[serde(default)]
    pub import_file: Option<String>,
}

/// The admin's answer to a node's fetch: what the store resolves to for
/// the node's kind and id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    /// The store's version this was resolved at.
    pub version: i64,
    pub kind: String,
    pub node: String,
    /// The store's keys for the node, nested as its file nests them; a
    /// secret opened (or its `gcp-sm://`/`aws-sm://` reference).
    pub config: Value,
    /// Where each key came from.
    pub sources: BTreeMap<String, Source>,
    /// Whether this node's file has been imported (once per node).
    pub imported: bool,
    /// The content keys whose records this node's import has moved to
    /// their tables ([`crate::content`]): its file's are drift from then.
    #[serde(default)]
    pub moved: Vec<String>,
    /// The releases whose promoted keys ([`crate::promoted`]) this node's
    /// import has taken: until then its file's values for them stand.
    #[serde(default)]
    pub promoted: Vec<String>,
}

/// What a node's file import asks of the admin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportRequest {
    pub node: String,
    pub service: String,
    /// The file as written, `${NAME}` and all.
    pub toml: String,
    /// The records of each content key the node's kind moves to a table
    /// ([`crate::content`]), from its file or else its import file, as the
    /// node reads them (`${NAME}` and secret references resolved): the
    /// admin cannot read the node's environment.
    #[serde(default)]
    pub content: BTreeMap<String, Value>,
}

/// What the admin answers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportAnswer {
    /// The file was imported now, or before.
    pub imported: bool,
    /// It was imported before, and not again.
    pub already: bool,
    /// The keys written.
    #[serde(default)]
    pub written: Vec<String>,
    /// The keys left out, with why.
    #[serde(default)]
    pub skipped: Vec<String>,
    /// The disagreements left for an administrator.
    #[serde(default)]
    pub conflicts: Vec<String>,
    /// What each content key's move did, record by record.
    #[serde(default)]
    pub moved: Vec<String>,
}

/// The binary's environment and command-line overrides, by key: they
/// always win (Q3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pins(BTreeMap<String, Value>);

impl Pins {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pin `key` (as the file writes it) to `value` when it is given.
    pub fn set<V: Serialize>(&mut self, key: &str, value: Option<V>) -> &mut Self {
        if let Some(v) = value.and_then(|v| serde_json::to_value(v).ok()) {
            self.0.insert(key.to_string(), v);
        }
        self
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Lay the pins over `config`.
    pub fn apply(&self, config: &mut Value) {
        for (k, v) in &self.0 {
            set_at(config, k, v.clone());
        }
    }
}

/// Each record's file fields read into the field they fill (a file that
/// does not read is left named, for the admin to refuse with its reason).
fn inline_files(records: &mut Value, files: &[(&str, &str)]) {
    if files.is_empty() {
        return;
    }
    let each: Vec<&mut Value> = match records {
        Value::Array(items) => items.iter_mut().collect(),
        other => vec![other],
    };
    for record in each {
        let Some(obj) = record.as_object_mut() else {
            continue;
        };
        for (file_field, into) in files {
            let Some(path) = obj
                .get(*file_field)
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            match std::fs::read_to_string(&path) {
                Ok(contents) => {
                    obj.remove(*file_field);
                    obj.insert((*into).to_string(), Value::String(contents));
                }
                Err(e) => tracing::warn!(
                    path,
                    error = %e,
                    "Settings: a file a record names could not be read"
                ),
            }
        }
    }
}

/// The value at the dotted `key`.
pub fn get_at<'a>(doc: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(doc, |at, part| at.get(part))
}

/// Put `value` at the dotted `key`, making tables on the way.
pub fn set_at(doc: &mut Value, key: &str, value: Value) {
    crate::import::insert_at(doc, key, value)
}

/// Remove the dotted `key`; a table left empty stays (an empty section is
/// its defaults, as an absent one is).
pub fn remove_at(doc: &mut Value, key: &str) {
    let parts: Vec<&str> = key.split('.').collect();
    let mut at = doc;
    for (i, part) in parts.iter().enumerate() {
        let Value::Object(map) = at else { return };
        if i + 1 == parts.len() {
            map.remove(*part);
            return;
        }
        match map.get_mut(*part) {
            Some(next) => at = next,
            None => return,
        }
    }
}

/// A node's file read for delivery: expanded as the binary reads it
/// (`${NAME}` from the environment, secret references fetched), as JSON,
/// with the dotted paths of the values naming `${NAME}`.
#[derive(Debug, Clone, Default)]
pub struct NodeFile {
    pub text: Option<String>,
    pub value: Value,
    /// The paths whose raw value names an environment variable.
    pub env_paths: BTreeSet<String>,
    /// `[settings] import_file`'s text: imported with the file at the
    /// node's first start, never applied from here.
    pub import_text: Option<String>,
}

impl NodeFile {
    /// No file: the defaults alone.
    pub fn none() -> Self {
        Self {
            text: None,
            value: Value::Object(Map::new()),
            env_paths: BTreeSet::new(),
            import_text: None,
        }
    }

    /// Read `text` as the binary does.
    pub fn read(text: &str) -> anyhow::Result<Self> {
        let raw: toml::Value = toml::from_str(text)?;
        let mut env_paths = BTreeSet::new();
        env_named(&serde_json::to_value(&raw)?, "", &mut env_paths);
        let mut expanded = raw;
        fcp_core::config::resolve_toml_references(&mut expanded, &|name| std::env::var(name).ok())?;
        fcp_core::secrets::resolve_toml_secrets(&mut expanded)?;
        Ok(Self {
            text: Some(text.to_string()),
            value: serde_json::to_value(expanded)?,
            env_paths,
            import_text: None,
        })
    }

    /// With `[settings] import_file` (`path`, beside `config_path` when
    /// relative) read for the node's first import.
    pub fn with_import_file(
        mut self,
        path: Option<&str>,
        config_path: Option<&std::path::Path>,
    ) -> anyhow::Result<Self> {
        let Some(path) = path.filter(|p| !p.trim().is_empty()) else {
            return Ok(self);
        };
        let mut full = std::path::PathBuf::from(path);
        if full.is_relative() {
            if let Some(dir) = config_path.and_then(|p| p.parent()) {
                full = dir.join(full);
            }
        }
        let text = std::fs::read_to_string(&full)
            .map_err(|e| anyhow::anyhow!("[settings] import_file {}: {e}", full.display()))?;
        let mut seed = toml::from_str::<toml::Value>(&text)
            .map_err(|e| anyhow::anyhow!("[settings] import_file {}: {e}", full.display()))?;
        // `${NAME}` in a seed is the environment's value now, imported as
        // a value (C8b): a seed is what the store starts with, and a
        // deployment's address is known only from its environment. In the
        // node's own file it stays a pin.
        if text.contains("${") {
            fcp_core::config::resolve_toml_references(&mut seed, &|name| std::env::var(name).ok())
                .map_err(|e| anyhow::anyhow!("[settings] import_file {}: {e}", full.display()))?;
            self.import_text = Some(toml::to_string(&seed)?);
        } else {
            self.import_text = Some(text);
        }
        Ok(self)
    }

    /// What the node's first import sends: its file over the import file,
    /// the file winning where both set a key. `None` with neither.
    pub fn import_document(&self) -> Option<String> {
        let Some(seed) = &self.import_text else {
            return self.text.clone();
        };
        let mut merged: toml::Value = toml::from_str(seed).ok()?;
        if let Some(text) = &self.text {
            let own: toml::Value = toml::from_str(text).ok()?;
            merge_toml(&mut merged, own);
        }
        toml::to_string(&merged).ok()
    }

    /// The records of each content key `kind` moves to a table
    /// ([`crate::content`]) that the file sets, else its import file, as
    /// the node reads them.
    pub fn moved_content(&self, kind: &str) -> anyhow::Result<BTreeMap<String, Value>> {
        let seed = match &self.import_text {
            Some(text) => {
                let mut seed: toml::Value = toml::from_str(text)?;
                fcp_core::secrets::resolve_toml_secrets(&mut seed)?;
                Some(serde_json::to_value(seed)?)
            }
            None => None,
        };
        let mut out = BTreeMap::new();
        for m in crate::content::moved_for(kind) {
            let found =
                get_at(&self.value, m.key).or_else(|| seed.as_ref().and_then(|s| get_at(s, m.key)));
            if let Some(v) = found {
                let mut v = v.clone();
                inline_files(&mut v, crate::content::inlined_files(m.key));
                out.insert(m.key.to_string(), v);
                // What the admin places the records by, as this node
                // reads it.
                for key in m.context {
                    let found = get_at(&self.value, key)
                        .or_else(|| seed.as_ref().and_then(|s| get_at(s, key)));
                    if let Some(v) = found {
                        out.insert(key.to_string(), v.clone());
                    }
                }
            }
        }
        Ok(out)
    }

    /// The releases with keys of `kind` promoted to the store
    /// ([`crate::promoted`]) that this file (or its import file) sets and
    /// `delivered` does not say were taken: the node's import is asked
    /// again for them.
    pub fn pending_promotions(&self, kind: &str, delivered: &Delivery) -> Vec<String> {
        let seed: Option<Value> = self
            .import_text
            .as_deref()
            .and_then(|t| toml::from_str::<toml::Value>(t).ok())
            .and_then(|v| serde_json::to_value(v).ok());
        let mut out: Vec<String> = Vec::new();
        for p in crate::promoted::promoted_for(kind) {
            let set = get_at(&self.value, p.key).is_some()
                || seed.as_ref().is_some_and(|s| get_at(s, p.key).is_some());
            if set
                && !delivered.promoted.iter().any(|r| r == p.since)
                && !out.iter().any(|r| r == p.since)
            {
                out.push(p.since.to_string());
            }
        }
        out
    }

    /// The content keys this file (or its import file) sets that `kind`
    /// moves and `delivered` does not say were moved: the node's import is
    /// asked again for them.
    pub fn pending_moves(&self, kind: &str, delivered: &Delivery) -> Vec<String> {
        let seed: Option<Value> = self
            .import_text
            .as_deref()
            .and_then(|t| toml::from_str::<toml::Value>(t).ok())
            .and_then(|v| serde_json::to_value(v).ok());
        crate::content::moved_for(kind)
            .filter(|m| {
                get_at(&self.value, m.key).is_some()
                    || seed.as_ref().is_some_and(|s| get_at(s, m.key).is_some())
            })
            .filter(|m| !delivered.moved.iter().any(|k| k == m.key))
            .map(|m| m.key.to_string())
            .collect()
    }

    /// Whether the store key `key` is set in this file by a value naming
    /// `${NAME}`.
    fn names_environment(&self, key: &str) -> bool {
        self.env_paths.iter().any(|p| {
            p == key || p.starts_with(&format!("{key}.")) || p.starts_with(&format!("{key}["))
        })
    }
}

/// `over` laid on `base`, table by table; anything else replaced.
fn merge_toml(base: &mut toml::Value, over: toml::Value) {
    match (base, over) {
        (toml::Value::Table(base), toml::Value::Table(over)) => {
            for (k, v) in over {
                match base.get_mut(&k) {
                    Some(have) => merge_toml(have, v),
                    None => {
                        base.insert(k, v);
                    }
                }
            }
        }
        (base, over) => *base = over,
    }
}

fn env_named(value: &Value, path: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::String(s) if s.contains("${") => {
            out.insert(path.to_string());
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                env_named(item, &format!("{path}[{i}]"), out);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                env_named(v, &p, out);
            }
        }
        _ => {}
    }
}

/// A service's keys as delivery needs them.
#[derive(Debug, Clone)]
pub struct Keys {
    pub kind: &'static str,
    pub keys: Vec<StoreKey>,
    /// The content keys this kind moves to tables ([`crate::content`]).
    pub moved: Vec<&'static str>,
}

impl Keys {
    pub fn of(service: &Service) -> Result<Self, String> {
        Ok(Self {
            kind: service.kind,
            keys: store_keys(service)?,
            moved: crate::content::moved_for(service.kind)
                .map(|m| m.key)
                .collect(),
        })
    }

    pub fn for_kind(kind: &str) -> Result<Self, String> {
        let service = crate::service(kind).ok_or_else(|| format!("{kind} is not a service"))?;
        Self::of(&service)
    }

    fn is_restart(&self, key: &str) -> bool {
        self.keys
            .iter()
            .any(|k| k.key == key && matches!(k.apply, Apply::Restart(_)))
    }
}

/// The configuration a node runs with, and what its file says beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Composed {
    pub config: Value,
    /// Store keys the file sets that are not applied: the file was
    /// imported, and the store holds them now.
    pub drift: Vec<String>,
    /// Keys the file pins by naming `${NAME}`, and the binary's pins.
    pub pins: Vec<String>,
}

/// Make a node's configuration (see the module's notes): the store's
/// answer (none in bootstrap-only mode or before any), the file, the pins.
pub fn compose(
    keys: &Keys,
    delivered: Option<&Delivery>,
    file: &NodeFile,
    pins: &Pins,
) -> Composed {
    let mut config = file.value.clone();
    if !config.is_object() {
        config = Value::Object(Map::new());
    }
    let imported = delivered.is_some_and(|d| d.imported);
    let mut drift = Vec::new();
    let mut file_pins = Vec::new();
    for k in &keys.keys {
        let in_file = get_at(&file.value, &k.key).is_some();
        let env = in_file && file.names_environment(&k.key);
        if env {
            file_pins.push(k.key.clone());
            continue;
        }
        if in_file && !imported && delivered.is_some() {
            // Not imported yet: the file is what the node runs on.
            continue;
        }
        if in_file && delivered.is_none() {
            // Bootstrap-only or the file alone.
            continue;
        }
        if in_file
            && delivered.is_some_and(|d| {
                crate::promoted::promoted_for(keys.kind)
                    .any(|p| p.key == k.key && !d.promoted.iter().any(|r| r == p.since))
            })
        {
            // Promoted to the store after this node's import, which has
            // not taken it yet: the file's value is what it ran on.
            continue;
        }
        if in_file {
            drift.push(k.key.clone());
        }
        remove_at(&mut config, &k.key);
        if let Some(v) = delivered.and_then(|d| get_at(&d.config, &k.key)) {
            set_at(&mut config, &k.key, v.clone());
        }
    }
    // Content moved to a table: the file's records are what the node runs
    // on until its move is recorded, then drift.
    for key in &keys.moved {
        let moved = delivered.is_some_and(|d| d.moved.iter().any(|k| k == key));
        if moved && get_at(&file.value, key).is_some() {
            drift.push(key.to_string());
            remove_at(&mut config, key);
        }
    }
    pins.apply(&mut config);
    drift.sort();
    let mut all_pins: BTreeSet<String> = file_pins.into_iter().collect();
    all_pins.extend(pins.keys().cloned());
    Composed {
        config,
        drift,
        pins: all_pins.into_iter().collect(),
    }
}

/// What a running node applies of `desired`: every live key as it is
/// there, every restart key as the node started with it. Returns the
/// configuration and the restart keys that differ (pending).
pub fn hold_restart(keys: &Keys, started: &Value, desired: &Value) -> (Value, Vec<String>) {
    let mut applied = desired.clone();
    let mut pending = Vec::new();
    for k in &keys.keys {
        if !keys.is_restart(&k.key) {
            continue;
        }
        let was = get_at(started, &k.key);
        if was != get_at(desired, &k.key) {
            pending.push(k.key.clone());
            match was {
                Some(v) => set_at(&mut applied, &k.key, v.clone()),
                None => remove_at(&mut applied, &k.key),
            }
        }
    }
    (applied, pending)
}

/// The store keys whose values differ between two configurations.
pub fn changed(keys: &Keys, old: &Value, new: &Value) -> Vec<String> {
    keys.keys
        .iter()
        .filter(|k| get_at(old, &k.key) != get_at(new, &k.key))
        .map(|k| k.key.clone())
        .collect()
}

/// Resolve every secret-manager reference in a delivered configuration
/// (`gcp-sm://…`, `aws-sm://…`), where it is used (§2.4).
pub fn resolve_references(value: &mut Value, path: &str) -> anyhow::Result<()> {
    match value {
        // A `*_file` key's reader fetches its own, as a file's do.
        Value::String(s) if fcp_core::secrets::is_reference(s) && !path.ends_with("_file") => {
            *s = fcp_core::secrets::resolve_value(path, s)?;
        }
        Value::Array(items) => {
            for item in items {
                resolve_references(item, path)?;
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                resolve_references(v, &p)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The keys a file sets, by kind, for `--check-config` (§2.7).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileReport {
    /// Bootstrap keys the file sets.
    pub bootstrap: Vec<String>,
    /// Keys pinned: by `${NAME}` in the file, and by the binary's pins.
    pub pins: Vec<String>,
    /// Store keys the file sets: drift once the file has been imported.
    pub store: Vec<String>,
    /// Content the file sets that moves to a table at the first start
    /// ([`crate::content`]): drift after.
    pub moved: Vec<String>,
}

pub fn file_report(service: &Service, keys: &Keys, file: &NodeFile, pins: &Pins) -> FileReport {
    let bootstrap = service
        .settings()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| matches!(s.apply, Apply::Bootstrap))
        .filter(|s| get_at(&file.value, &s.key).is_some())
        .map(|s| s.key)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let composed = compose(
        keys,
        Some(&Delivery {
            version: 0,
            kind: keys.kind.into(),
            node: String::new(),
            config: Value::Object(Map::new()),
            sources: BTreeMap::new(),
            imported: true,
            moved: Vec::new(),
            promoted: crate::promoted::releases_for(keys.kind)
                .into_iter()
                .map(String::from)
                .collect(),
        }),
        file,
        pins,
    );
    FileReport {
        bootstrap,
        pins: composed.pins,
        store: composed.drift,
        moved: keys
            .moved
            .iter()
            .filter(|k| get_at(&file.value, k).is_some())
            .map(|k| k.to_string())
            .collect(),
    }
}

impl FileReport {
    /// As `--check-config` prints it; `imported` when known (from the
    /// node's last-known-good file).
    pub fn render(&self, imported: Option<bool>) -> String {
        let list = |keys: &[String]| {
            if keys.is_empty() {
                "none".to_string()
            } else {
                keys.join(", ")
            }
        };
        let store = match imported {
            Some(true) => "drift (the file was imported; not applied)",
            Some(false) => "imported into the store at the next start",
            None => "imported at the first start that reaches the admin, drift after",
        };
        let mut out = format!(
            "# settings (docs/CONFIGURATION_IN_DATABASE.md §2.3, §2.7)\n\
             # bootstrap: {}\n# pins: {}\n# store keys in the file, {store}: {}\n",
            list(&self.bootstrap),
            list(&self.pins),
            list(&self.store),
        );
        if !self.moved.is_empty() {
            out.push_str(&format!(
                "# records in the file, moved to their tables at the first start that \
                 reaches the admin, drift after (§2.9): {}\n",
                list(&self.moved)
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn keys() -> Keys {
        Keys::for_kind("registrar").unwrap()
    }

    fn delivery(config: Value, imported: bool) -> Delivery {
        Delivery {
            version: 7,
            kind: "registrar".into(),
            node: "reg-1".into(),
            config,
            sources: BTreeMap::new(),
            imported,
            moved: Vec::new(),
            promoted: Vec::new(),
        }
    }

    const FILE: &str = r#"
[service]
node_id = "reg-1"

[registrar]
realm = "file.example"
digest_uri_check = false

[http]
api_token = "${REG_TOKEN_FOR_TEST}"

[storage]
database_url = "postgresql://db/fcp"
"#;

    #[test]
    fn the_file_wins_until_it_is_imported_then_it_is_drift() {
        std::env::set_var("REG_TOKEN_FOR_TEST", "from-env");
        let file = NodeFile::read(FILE).unwrap();
        let store = json!({"registrar": {"realm": "store.example"}, "http": {"api_token": "s"}});
        // Before the import: the file's value.
        let c = compose(
            &keys(),
            Some(&delivery(store.clone(), false)),
            &file,
            &Pins::new(),
        );
        assert_eq!(c.config["registrar"]["realm"], "file.example");
        assert!(c.drift.is_empty());
        // After: the store's, and the file's keys are drift; a key the
        // store does not hold falls to its default.
        let c = compose(&keys(), Some(&delivery(store, true)), &file, &Pins::new());
        assert_eq!(c.config["registrar"]["realm"], "store.example");
        assert!(get_at(&c.config, "registrar.digest_uri_check").is_none());
        assert_eq!(
            c.drift,
            vec!["registrar.digest_uri_check", "registrar.realm"]
        );
        // `${NAME}` is the node's own: a pin, never drift.
        assert_eq!(c.config["http"]["api_token"], "from-env");
        assert_eq!(c.pins, vec!["http.api_token"]);
        // Bootstrap stays from the file.
        assert_eq!(c.config["storage"]["database_url"], "postgresql://db/fcp");
    }

    #[test]
    fn a_promoted_key_is_the_files_until_the_node_takes_it() {
        // The admin's Redis was bootstrap until v0.25.810: an admin that
        // imported its file before kept it in the file alone.
        let keys = Keys::for_kind("admin").unwrap();
        let file = NodeFile::read(
            r#"
[cluster]
redis_url = "redis://redis:6379"
"#,
        )
        .unwrap();
        let mut d = Delivery {
            version: 3,
            kind: "admin".into(),
            node: "admin-1".into(),
            config: json!({}),
            sources: BTreeMap::new(),
            imported: true,
            moved: Vec::new(),
            promoted: Vec::new(),
        };
        let c = compose(&keys, Some(&d), &file, &Pins::new());
        assert_eq!(c.config["cluster"]["redis_url"], "redis://redis:6379");
        assert!(c.drift.is_empty());
        assert_eq!(file.pending_promotions("admin", &d), vec!["0.25.810"]);
        // Taken: the store's value, and the file's is drift.
        d.promoted = vec!["0.25.810".into()];
        d.config = json!({"cluster": {"redis_url": "redis://redis:6379"}});
        let c = compose(&keys, Some(&d), &file, &Pins::new());
        assert_eq!(c.config["cluster"]["redis_url"], "redis://redis:6379");
        assert_eq!(c.drift, vec!["cluster.redis_url"]);
        assert!(file.pending_promotions("admin", &d).is_empty());
        // A file that does not set it asks for nothing.
        d.promoted.clear();
        let empty = NodeFile::read("").unwrap();
        assert!(empty.pending_promotions("admin", &d).is_empty());
    }

    #[test]
    fn moved_records_are_the_files_until_their_move_is_recorded() {
        let keys = Keys::for_kind("call-manager").unwrap();
        let file = NodeFile::read(
            r#"
[[trunks]]
name = "carrier"
hosts = ["10.0.0.1"]
"#,
        )
        .unwrap();
        let mut d = Delivery {
            version: 3,
            kind: "call-manager".into(),
            node: "cm-1".into(),
            config: json!({}),
            sources: BTreeMap::new(),
            imported: true,
            moved: Vec::new(),
            promoted: Vec::new(),
        };
        // Imported, the trunks not moved yet (an upgrade): still the file's.
        let c = compose(&keys, Some(&d), &file, &Pins::new());
        assert_eq!(c.config["trunks"][0]["name"], "carrier");
        assert!(c.drift.is_empty());
        assert_eq!(file.pending_moves("call-manager", &d), vec!["trunks"]);
        // Moved: drift, and the node runs on the table's.
        d.moved = vec!["trunks".into()];
        let c = compose(&keys, Some(&d), &file, &Pins::new());
        assert!(get_at(&c.config, "trunks").is_none());
        assert_eq!(c.drift, vec!["trunks"]);
        assert!(file.pending_moves("call-manager", &d).is_empty());
        // On the file alone, always the file's.
        let c = compose(&keys, None, &file, &Pins::new());
        assert_eq!(c.config["trunks"][0]["name"], "carrier");
        let moved = file.moved_content("call-manager").unwrap();
        assert_eq!(moved["trunks"][0]["hosts"][0], "10.0.0.1");
        let r = file_report(
            &crate::service("call-manager").unwrap(),
            &keys,
            &file,
            &Pins::new(),
        );
        assert_eq!(r.moved, vec!["trunks"]);
        assert!(r.store.is_empty());
        assert!(r.render(None).contains("moved to their tables"));
    }

    #[test]
    fn a_pin_always_wins() {
        let file = NodeFile::none();
        let mut pins = Pins::new();
        pins.set("sip.udp_bind", Some("127.0.0.1:5999"));
        pins.set::<String>("sip.tcp_bind", None);
        let store = json!({"sip": {"udp_bind": "0.0.0.0:5060", "tcp_bind": "0.0.0.0:5070"}});
        let c = compose(&keys(), Some(&delivery(store, true)), &file, &pins);
        assert_eq!(c.config["sip"]["udp_bind"], "127.0.0.1:5999");
        assert_eq!(c.config["sip"]["tcp_bind"], "0.0.0.0:5070");
        assert_eq!(c.pins, vec!["sip.udp_bind"]);
    }

    #[test]
    fn a_restart_key_keeps_what_the_node_started_with() {
        let k = keys();
        let started = json!({"sip": {"tcp_bind": "0.0.0.0:5060"}, "registrar": {"realm": "a"}});
        let desired = json!({"sip": {"tcp_bind": "0.0.0.0:5070"}, "registrar": {"realm": "b"}});
        let (applied, pending) = hold_restart(&k, &started, &desired);
        assert_eq!(applied["sip"]["tcp_bind"], "0.0.0.0:5060");
        assert_eq!(applied["registrar"]["realm"], "b");
        assert_eq!(pending, vec!["sip.tcp_bind"]);
        assert_eq!(changed(&k, &started, &applied), vec!["registrar.realm"]);
        // Back to what it started with: nothing pending.
        let (_, pending) = hold_restart(&k, &started, &started);
        assert!(pending.is_empty());
    }

    #[test]
    fn check_config_names_bootstrap_pins_and_store_keys() {
        std::env::set_var("REG_TOKEN_FOR_TEST", "from-env");
        let service = crate::service("registrar").unwrap();
        let file = NodeFile::read(FILE).unwrap();
        let mut pins = Pins::new();
        pins.set("sip.sips_bind", Some("127.0.0.1:5061"));
        let r = file_report(&service, &keys(), &file, &pins);
        assert_eq!(r.bootstrap, vec!["service.node_id", "storage.database_url"]);
        assert_eq!(r.pins, vec!["http.api_token", "sip.sips_bind"]);
        assert_eq!(
            r.store,
            vec!["registrar.digest_uri_check", "registrar.realm"]
        );
        assert!(r.render(Some(true)).contains("drift"));
    }
}
