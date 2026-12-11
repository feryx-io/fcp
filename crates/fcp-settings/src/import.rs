//! From TOML to the settings store, and back
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.7, C2b).
//!
//! Pure: documents and the store's rows in, the writes an import would
//! make, its conflicts and what it left out. The admin saves them
//! (`fcp_core::settings::SettingsStore::save_settings_import`).
//!
//! **What is imported.** Every key the store takes ([`crate::store`]) that a
//! document sets to something other than the code's default. Bootstrap,
//! never-read and content keys are left out and reported, and so is a value
//! naming an environment variable (`${NAME}`): the node resolves it, so it
//! stays the node's own (a pin, C3). Content stays in files until C9. A
//! list of tables is taken whole. A secret is sealed as any save seals it,
//! or kept as a secret-manager reference when it is one.
//!
//! **Where it goes.** A service's file, of a kind and maybe a node:
//! - a platform setting to the platform layer, unless something is there
//!   already;
//! - a service setting to its kind's layer, the same way;
//! - a node setting to the node's own layer when the node is named (its
//!   file is its own: the value is written), else to the kind's layer as
//!   its default, the same way as a service setting.
//!
//! Where the platform or the kind already has a value and the document's
//! differs, the first value stands and the disagreement is a conflict for
//! the administrator to settle. A secret's values are never in a conflict,
//! only that they differ.
//!
//! **`config_settings`.** Each `_system` row is read as its section of its
//! service's file, but its node settings are never taken from it: the row
//! is shared by every node, and C0 kept each node's own out of it. Those
//! come from each node's own file (C3).
//!
//! **An export** ([`export`]) is the whole store as one TOML document, a
//! table per layer: `[platform]`, `[service.<kind>]` and
//! `[node.<kind>.<node>]`, each with the keys nested as a file nests them,
//! and `[unset]` naming the keys set to none (TOML has no null). Imported
//! back ([`plan_layered`]), it sets what it says, layer by layer.

use crate::catalog::{Scope, Service};
use crate::store::{self, Catalog, Row, StoreKey};
use fcp_core::settings::{Layer, SettingAddress, SettingValue, StoredSetting};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A key left out of an import, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    /// The key as the document has it (for a `config_settings` row, its
    /// key within the service).
    pub key: String,
    pub why: String,
}

/// A value an import would write.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposed {
    pub address: SettingAddress,
    pub value: SettingValue,
    /// Where it was read: `the file of call-manager node cm-2`.
    pub source: String,
    /// One of the admin's own lifelines (§2.8), which a change confirms.
    pub lifeline: bool,
}

/// A value an import found that disagrees with the one in force.
#[derive(Debug, Clone, PartialEq)]
pub struct Disagreement {
    pub address: SettingAddress,
    pub secret: bool,
    /// The value that stands; none for a secret.
    pub kept: Option<Value>,
    /// The value seen; none for a secret.
    pub seen: Option<Value>,
    /// Where it was seen.
    pub source: String,
    /// The node whose file it is, when there is one.
    pub node: Option<String>,
}

/// What an import comes to.
#[derive(Debug, Clone, Default)]
pub struct ImportPlan {
    pub writes: Vec<Proposed>,
    pub conflicts: Vec<Disagreement>,
    /// Keys already set to the value found.
    pub unchanged: Vec<SettingAddress>,
    /// Keys that are not settings, or not this source's to give.
    pub skipped: Vec<Skipped>,
    /// Values their setting's schema refuses, or keys that a layered
    /// document puts where they cannot go.
    pub invalid: Vec<Skipped>,
}

impl ImportPlan {
    fn absorb(&mut self, other: ImportPlan) {
        self.writes.extend(other.writes);
        self.conflicts.extend(other.conflicts);
        self.unchanged.extend(other.unchanged);
        self.skipped.extend(other.skipped);
        self.invalid.extend(other.invalid);
    }
}

/// One document to import: a service's configuration, as its file has it.
#[derive(Debug, Clone)]
pub struct Unit<'a> {
    pub kind: &'a str,
    /// The node whose file it is; none for a kind's file, or a shared row.
    pub node: Option<&'a str>,
    pub doc: &'a Value,
    pub source: String,
    /// A shared `config_settings` row: its node settings are never taken.
    pub shared_row: bool,
}

/// The value at the dotted `key` of `doc`.
pub fn value_at<'a>(doc: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(doc, |at, part| at.get(part))
}

/// `value` put at the dotted `key` of an object.
pub fn insert_at(doc: &mut Value, key: &str, value: Value) {
    let parts: Vec<&str> = key.split('.').collect();
    let mut at = doc;
    for (i, part) in parts.iter().enumerate() {
        if !at.is_object() {
            *at = Value::Object(Map::new());
        }
        let Value::Object(map) = at else { return };
        if i + 1 == parts.len() {
            map.insert(part.to_string(), value);
            return;
        }
        at = map
            .entry(part.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
}

/// Whether a value names an environment variable anywhere inside it.
fn names_environment(value: &Value) -> bool {
    match value {
        Value::String(s) => s.contains("${"),
        Value::Array(items) => items.iter().any(names_environment),
        Value::Object(map) => map.values().any(names_environment),
        _ => false,
    }
}

/// The code's default for `key`: the service's defaults, else the
/// setting's schema default.
fn default_of(defaults: Option<&Value>, key: &StoreKey) -> Option<Value> {
    match defaults {
        Some(d) => value_at(d, &key.key).cloned(),
        None => key.schema.get("default").cloned(),
    }
}

/// Whether `value` is the code's default for `key`.
fn is_default(defaults: Option<&Value>, key: &StoreKey, value: &Value) -> bool {
    match default_of(defaults, key) {
        Some(d) => &d == value,
        None => value.is_null(),
    }
}

/// The store keys a service's document sets, and every other key it sets
/// with why it is not taken. With `skip_defaults`, a value equal to the
/// code's default is not taken (nor reported).
pub fn values_in(
    service: &Service,
    keys: &[StoreKey],
    doc: &Value,
    skip_defaults: bool,
) -> (Vec<(String, Value)>, Vec<Skipped>) {
    let settings = service.settings().unwrap_or_default();
    let stops: BTreeSet<String> = settings
        .iter()
        .map(|s| s.key.clone())
        .chain(service.collections().into_iter().map(|c| c.key))
        .collect();
    let by_key: BTreeMap<&str, &StoreKey> = keys.iter().map(|k| (k.key.as_str(), k)).collect();
    let defaults = if skip_defaults {
        service.defaults()
    } else {
        None
    };
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    let mut walk = Walker {
        service,
        stops: &stops,
        by_key: &by_key,
        defaults: defaults.as_ref(),
        skip_defaults,
        found: &mut found,
        skipped: &mut skipped,
    };
    match doc {
        Value::Object(map) => {
            for (name, v) in map {
                walk.walk(name, v);
            }
        }
        Value::Null => {}
        _ => skipped.push(Skipped {
            key: String::new(),
            why: format!("{}: a configuration is a table", service.kind),
        }),
    }
    (found, skipped)
}

struct Walker<'a> {
    service: &'a Service,
    stops: &'a BTreeSet<String>,
    by_key: &'a BTreeMap<&'a str, &'a StoreKey>,
    defaults: Option<&'a Value>,
    skip_defaults: bool,
    found: &'a mut Vec<(String, Value)>,
    skipped: &'a mut Vec<Skipped>,
}

impl Walker<'_> {
    fn walk(&mut self, path: &str, value: &Value) {
        if let Some(key) = self.by_key.get(path) {
            if self.skip_defaults && is_default(self.defaults, key, value) {
                return;
            }
            if names_environment(value) {
                self.skipped.push(Skipped {
                    key: path.to_string(),
                    why: format!(
                        "{}: `{path}` names an environment variable (`${{NAME}}`), which \
                         the node resolves: it stays the node's own",
                        self.service.kind
                    ),
                });
                return;
            }
            self.found.push((path.to_string(), value.clone()));
            return;
        }
        if !self.stops.contains(path) {
            if let Value::Object(map) = value {
                for (name, v) in map {
                    self.walk(&format!("{path}.{name}"), v);
                }
                return;
            }
        }
        // A key set to none is not worth a word.
        if value.is_null() {
            return;
        }
        self.skipped.push(Skipped {
            key: path.to_string(),
            why: store::refused(self.service, path),
        });
    }
}

/// A store key's value as kept: a secret sealed, or as its reference.
pub fn stored_value(key_secret: bool, value: Value) -> SettingValue {
    if !key_secret {
        return SettingValue::Value(value);
    }
    if let Value::String(s) = &value {
        if matches!(fcp_core::secrets::parse_reference(s), Ok(Some(_))) {
            return SettingValue::Reference(s.trim().to_string());
        }
    }
    SettingValue::Secret(value)
}

/// What a value compares as: a secret's opened value or reference text;
/// none when it was not opened.
fn comparable(value: &SettingValue) -> Option<Value> {
    value.resolved()
}

/// The values in force, and those an import has proposed so far.
struct Working {
    values: BTreeMap<SettingAddress, SettingValue>,
}

impl Working {
    fn new(existing: &[StoredSetting]) -> Self {
        Self {
            values: existing
                .iter()
                .map(|s| (s.address.clone(), s.value.clone()))
                .collect(),
        }
    }
}

/// Check a value against every service the address applies to.
fn check(catalog: &Catalog, address: &SettingAddress, value: &Value) -> Result<(), String> {
    for (service, key) in catalog.resolve_address(address)? {
        store::check_value(service, key, value)?;
    }
    Ok(())
}

/// Plan an import of service documents by §2.7's rule, against the rows
/// the store holds (secrets opened). Units are taken in order: the first
/// value for a platform or kind key stands.
pub fn plan(catalog: &Catalog, units: &[Unit<'_>], existing: &[StoredSetting]) -> ImportPlan {
    let mut working = Working::new(existing);
    let mut out = ImportPlan::default();
    for unit in units {
        let Some((service, keys)) = catalog.service(unit.kind) else {
            out.skipped.push(Skipped {
                key: String::new(),
                why: format!("{} is not a service", unit.kind),
            });
            continue;
        };
        let (found, skipped) = values_in(service, keys, unit.doc, true);
        out.skipped.extend(skipped);
        for (key, value) in found {
            let Some(k) = keys.iter().find(|k| k.key == key) else {
                continue;
            };
            let (address, per_node) = match k.scope {
                Scope::Platform => (
                    SettingAddress::platform(store::platform_name(unit.kind, &key)),
                    false,
                ),
                Scope::Service => (SettingAddress::service(unit.kind, &key), false),
                Scope::Node if unit.shared_row => {
                    out.skipped.push(Skipped {
                        key,
                        why: format!(
                            "{}: a node's own setting, never taken from the row every node \
                             shares: each node's comes from its own file",
                            unit.kind
                        ),
                    });
                    continue;
                }
                Scope::Node => match unit.node {
                    Some(node) => (SettingAddress::node(unit.kind, node, &key), true),
                    None => (SettingAddress::service(unit.kind, &key), false),
                },
            };
            // A secret's value is not repeated in a message (`check_value`).
            if let Err(why) = check(catalog, &address, &value) {
                out.invalid.push(Skipped {
                    key: address.label(),
                    why,
                });
                continue;
            }
            let new = stored_value(k.secret, value);
            match working.values.get(&address) {
                Some(old) if comparable(old) == comparable(&new) && comparable(old).is_some() => {
                    out.unchanged.push(address);
                }
                Some(old) if !per_node => {
                    let secret = k.secret || old.is_secret();
                    let duplicate = out
                        .conflicts
                        .iter_mut()
                        .find(|c| c.address == address && (secret || c.seen == comparable(&new)));
                    if duplicate.is_none() {
                        out.conflicts.push(Disagreement {
                            address,
                            secret,
                            kept: if secret { None } else { comparable(old) },
                            seen: if secret { None } else { comparable(&new) },
                            source: unit.source.clone(),
                            node: unit.node.map(str::to_string),
                        });
                    }
                }
                _ => {
                    let lifeline = store::is_admin_lifeline(catalog, &address);
                    working.values.insert(address.clone(), new.clone());
                    // A node's file imported twice in one plan: the last
                    // value is its own.
                    out.writes.retain(|w| w.address != address);
                    out.writes.push(Proposed {
                        address,
                        value: new,
                        source: unit.source.clone(),
                        lifeline,
                    });
                }
            }
        }
    }
    out
}

/// The `config_settings` sections the services read (`fcp_core::load_section`
/// in each binary), each with its kind in the catalog and where it sits
/// in the kind's file: (service, section, kind, key).
pub const CONFIG_SECTIONS: &[(&str, &str, &str, &str)] = &[
    ("call-manager", "registrar", "call-manager", "registrar"),
    ("call-manager", "calls", "call-manager", "calls"),
    ("call-manager", "media", "call-manager", "media"),
    ("call-manager", "routing", "call-manager", "routing"),
    ("call-manager", "events", "call-manager", "events"),
    ("call-manager", "b2bua", "call-manager", "b2bua"),
    ("call-manager", "pbx", "call-manager", "pbx"),
    ("call-manager", "queue", "call-manager", "queue"),
    ("call-manager", "presence", "call-manager", "presence"),
    ("sbc", "admission", "sbc", "core.admission"),
    ("sbc", "rate_limit", "sbc", "core.rate_limit"),
    ("sbc", "security", "sbc", "core.security"),
    ("sbc", "nat", "sbc", "core.nat"),
    ("sbc", "siprec", "sbc", "core.siprec"),
    ("sbc", "metrics", "sbc", "core.metrics"),
    ("sbc", "lcr", "sbc", "core.lcr"),
    (
        "sbc",
        "header_manipulation",
        "sbc",
        "core.header_manipulation",
    ),
    ("sbc", "stir_shaken", "sbc", "core.stir_shaken"),
    ("sbc", "b2bua", "sbc", "core.b2bua"),
    ("voicemail", "media", "voicemail", "media"),
    ("voicemail", "events", "voicemail", "events"),
    ("voicemail", "voicemail", "voicemail", "voicemail"),
    ("voicemail", "b2bua", "voicemail", "b2bua"),
    ("voicemail", "cluster", "voicemail", "cluster"),
    ("ivr", "media", "ivr", "media"),
    ("ivr", "events", "ivr", "events"),
    ("ivr", "flows", "ivr", "flows"),
    ("ivr", "b2bua", "ivr", "b2bua"),
    ("ivr", "cluster", "ivr", "cluster"),
    ("conference", "media", "conference", "media"),
    ("conference", "events", "conference", "events"),
    ("conference", "conference", "conference", "conference"),
    ("conference", "ai", "conference", "ai"),
    ("conference", "b2bua", "conference", "b2bua"),
    ("conference", "cluster", "conference", "cluster"),
    ("presence", "presence", "presence", "presence"),
    ("presence", "redis", "presence", "redis"),
    ("presence", "xcap", "presence", "xcap"),
    ("presence", "webhook", "presence", "webhooks"),
    ("presence", "cluster", "presence", "cluster"),
    ("media", "media", "media", "media"),
    ("media", "recording", "media", "recording"),
    ("media", "ai", "media", "ai"),
    ("media", "cluster", "media", "cluster"),
    ("events-server", "websocket", "events", "websocket"),
    ("events-server", "event_bus", "events", "event_bus"),
    ("events-server", "limits", "events", "limits"),
    ("events-server", "upstream", "events", "upstream"),
    ("events-server", "webhook", "events", "webhook"),
    ("events-server", "cluster", "events", "cluster"),
];

/// The kind and the key a `config_settings` section is, when a service
/// reads it.
pub fn config_section(service: &str, section: &str) -> Option<(&'static str, &'static str)> {
    CONFIG_SECTIONS
        .iter()
        .find(|(s, sec, _, _)| *s == service && *sec == section)
        .map(|(_, _, kind, key)| (*kind, *key))
}

/// The `config_settings` sections of `service` that a service reads.
pub fn config_sections_of(service: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    CONFIG_SECTIONS
        .iter()
        .filter(|(s, _, _, _)| *s == service)
        .map(|(_, sec, kind, key)| (*sec, *kind, *key))
        .collect()
}

/// A `config_settings` row, as the import reads it.
#[derive(Debug, Clone)]
pub struct ConfigRow {
    pub service: String,
    pub section: String,
    pub tenant_id: String,
    pub value: Value,
}

/// Plan the import of `config_settings`: each `_system` row a section of
/// its service's file, by §2.7's rule, its node settings left to each
/// node's own file. Rows are taken by service and section, so the first
/// value for a key shared by several (`events.server_url`) is the first
/// service's in that order.
pub fn plan_config_rows(
    catalog: &Catalog,
    rows: &[ConfigRow],
    existing: &[StoredSetting],
) -> ImportPlan {
    let mut rows: Vec<&ConfigRow> = rows.iter().collect();
    rows.sort_by(|a, b| (&a.service, &a.section).cmp(&(&b.service, &b.section)));
    let mut out = ImportPlan::default();
    let mut docs = Vec::new();
    for row in rows {
        let label = format!("{}/{}", row.service, row.section);
        if row.tenant_id != "_system" {
            out.skipped.push(Skipped {
                key: label,
                why: format!(
                    "tenant {}'s row: settings are the platform's, and no service reads a \
                     tenant's row",
                    row.tenant_id
                ),
            });
            continue;
        }
        let Some((kind, prefix)) = config_section(&row.service, &row.section) else {
            out.skipped.push(Skipped {
                key: label,
                why: "no service reads this section".into(),
            });
            continue;
        };
        let mut doc = Value::Object(Map::new());
        insert_at(&mut doc, prefix, row.value.clone());
        docs.push((kind, doc, format!("config_settings {label}")));
    }
    let units: Vec<Unit<'_>> = docs
        .iter()
        .map(|(kind, doc, source)| Unit {
            kind,
            node: None,
            doc,
            source: source.clone(),
            shared_row: true,
        })
        .collect();
    out.absorb(plan(catalog, &units, existing));
    out
}

/// Plan the import of an export ([`export`]): every value set where the
/// document puts it. A key at a layer its scope does not allow, or one
/// the store does not take, is invalid.
pub fn plan_layered(catalog: &Catalog, doc: &Value, existing: &[StoredSetting]) -> ImportPlan {
    let mut out = ImportPlan::default();
    let Some(top) = doc.as_object() else {
        out.invalid.push(Skipped {
            key: String::new(),
            why: "an export is a table".into(),
        });
        return out;
    };
    let mut values: Vec<(SettingAddress, Option<Value>)> = Vec::new();
    for (name, section) in top {
        match name.as_str() {
            "export" => {}
            "platform" => {
                let mut found = Vec::new();
                platform_walk(catalog, section, "", &mut found, &mut out.invalid);
                values.extend(
                    found
                        .into_iter()
                        .map(|(k, v)| (SettingAddress::platform(&k), Some(v))),
                );
            }
            "service" | "node" => {
                let Some(kinds) = section.as_object() else {
                    out.invalid.push(Skipped {
                        key: name.clone(),
                        why: format!("[{name}] holds a table per kind"),
                    });
                    continue;
                };
                for (kind, inner) in kinds {
                    let Some((service, keys)) = catalog.service(kind) else {
                        out.invalid.push(Skipped {
                            key: format!("{name}.{kind}"),
                            why: format!("{kind} is not a service"),
                        });
                        continue;
                    };
                    let docs: Vec<(Option<&str>, &Value)> = if name == "service" {
                        vec![(None, inner)]
                    } else {
                        match inner.as_object() {
                            Some(nodes) => {
                                nodes.iter().map(|(n, d)| (Some(n.as_str()), d)).collect()
                            }
                            None => {
                                out.invalid.push(Skipped {
                                    key: format!("node.{kind}"),
                                    why: "[node.<kind>] holds a table per node".into(),
                                });
                                continue;
                            }
                        }
                    };
                    for (node, d) in docs {
                        let (found, skipped) = values_in(service, keys, d, false);
                        out.invalid.extend(skipped);
                        for (key, value) in found {
                            let address = match node {
                                Some(n) => SettingAddress::node(kind, n, &key),
                                None => SettingAddress::service(kind, &key),
                            };
                            values.push((address, Some(value)));
                        }
                    }
                }
            }
            "unset" => unset_walk(section, &mut values, &mut out.invalid),
            other => out.invalid.push(Skipped {
                key: other.to_string(),
                why: "an export has [platform], [service], [node] and [unset]".into(),
            }),
        }
    }
    let mut working = Working::new(existing);
    for (address, value) in values {
        let applies = match catalog.resolve_address(&address) {
            Ok(a) => a,
            Err(why) => {
                out.invalid.push(Skipped {
                    key: address.label(),
                    why,
                });
                continue;
            }
        };
        let secret = applies.iter().any(|(_, k)| k.secret);
        let value = value.unwrap_or(Value::Null);
        if let Err(why) = check(catalog, &address, &value) {
            out.invalid.push(Skipped {
                key: address.label(),
                why,
            });
            continue;
        }
        let new = stored_value(secret, value);
        if let Some(old) = working.values.get(&address) {
            if comparable(old).is_some() && comparable(old) == comparable(&new) {
                out.unchanged.push(address);
                continue;
            }
        }
        let lifeline = store::is_admin_lifeline(catalog, &address);
        working.values.insert(address.clone(), new.clone());
        out.writes.push(Proposed {
            address,
            value: new,
            source: "an export".into(),
            lifeline,
        });
    }
    out
}

fn platform_walk(
    catalog: &Catalog,
    value: &Value,
    path: &str,
    found: &mut Vec<(String, Value)>,
    invalid: &mut Vec<Skipped>,
) {
    if !path.is_empty() && !catalog.platform_key(path).is_empty() {
        found.push((path.to_string(), value.clone()));
        return;
    }
    match value {
        Value::Object(map) => {
            for (name, v) in map {
                let next = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}.{name}")
                };
                platform_walk(catalog, v, &next, found, invalid);
            }
        }
        _ => invalid.push(Skipped {
            key: format!("platform.{path}"),
            why: catalog
                .resolve_address(&SettingAddress::platform(path))
                .err()
                .unwrap_or_default(),
        }),
    }
}

fn unset_walk(
    section: &Value,
    values: &mut Vec<(SettingAddress, Option<Value>)>,
    invalid: &mut Vec<Skipped>,
) {
    let keys = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    if let Some(p) = section.get("platform") {
        for k in keys(p) {
            values.push((SettingAddress::platform(&k), None));
        }
    }
    if let Some(kinds) = section.get("service").and_then(Value::as_object) {
        for (kind, list) in kinds {
            for k in keys(list) {
                values.push((SettingAddress::service(kind, &k), None));
            }
        }
    }
    if let Some(kinds) = section.get("node").and_then(Value::as_object) {
        for (kind, nodes) in kinds {
            for (node, list) in nodes.as_object().into_iter().flatten() {
                for k in keys(list) {
                    values.push((SettingAddress::node(kind, node, &k), None));
                }
            }
        }
    }
    if let Some(other) = section.as_object().and_then(|m| {
        m.keys()
            .find(|k| !["platform", "service", "node"].contains(&k.as_str()))
    }) {
        invalid.push(Skipped {
            key: format!("unset.{other}"),
            why: "[unset] names platform, service and node keys".into(),
        });
    }
}

/// The rows after `writes` (a value, or none to remove the row).
pub fn apply_writes(before: &[Row], writes: &[(SettingAddress, Option<Value>)]) -> Vec<Row> {
    let mut rows: BTreeMap<SettingAddress, Value> = before
        .iter()
        .map(|r| (r.address.clone(), r.value.clone()))
        .collect();
    for (address, value) in writes {
        match value {
            Some(v) => {
                rows.insert(address.clone(), v.clone());
            }
            None => {
                rows.remove(address);
            }
        }
    }
    rows.into_iter()
        .map(|(address, value)| Row { address, value })
        .collect()
}

fn touched(catalog: &Catalog, writes: &[(SettingAddress, Option<Value>)]) -> BTreeSet<String> {
    writes
        .iter()
        .flat_map(|(a, _)| catalog.resolve_address(a).unwrap_or_default())
        .map(|(s, _)| s.kind.to_string())
        .collect()
}

/// Put an import's writes through the services' own checks, as any change
/// is ([`store::validate_change`]). `strict`: refused as a whole, with the
/// reason. Otherwise the writes are taken by group, the platform's then
/// each kind's, and a group a service would refuse is left out with the
/// reason; what is kept is returned.
/// `node_file`: the import is a node's own file at its first start, held
/// to [`crate::catalog::Service::check_node_file`].
pub fn validate_import(
    catalog: &Catalog,
    before: &[Row],
    writes: Vec<Proposed>,
    strict: bool,
    node_file: bool,
) -> Result<(Vec<Proposed>, Vec<Skipped>), String> {
    let pairs = |ws: &[Proposed]| -> Vec<(SettingAddress, Option<Value>)> {
        ws.iter()
            .map(|w| (w.address.clone(), w.value.resolved()))
            .collect()
    };
    let all = pairs(&writes);
    let after = apply_writes(before, &all);
    match store::validate_change_as(catalog, &touched(catalog, &all), before, &after, node_file) {
        Ok(()) => return Ok((writes, Vec::new())),
        Err(e) if strict => return Err(e),
        Err(_) => {}
    }
    let mut groups: BTreeMap<String, Vec<Proposed>> = BTreeMap::new();
    for w in writes {
        let group = match w.address.layer {
            Layer::Platform => String::new(),
            _ => w.address.service.clone(),
        };
        groups.entry(group).or_default().push(w);
    }
    let mut kept: Vec<Proposed> = Vec::new();
    let mut dropped = Vec::new();
    let mut rows = before.to_vec();
    for (_, group) in groups {
        let ws = pairs(&group);
        let after = apply_writes(&rows, &ws);
        match store::validate_change_as(catalog, &touched(catalog, &ws), &rows, &after, node_file) {
            Ok(()) => {
                rows = after;
                kept.extend(group);
            }
            Err(why) => dropped.extend(group.into_iter().map(|w| Skipped {
                key: w.address.label(),
                why: why.clone(),
            })),
        }
    }
    Ok((kept, dropped))
}

/// Null object members dropped, at any depth: TOML has no null, and a
/// member left out is the same as one set to none.
fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, without_nulls(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(without_nulls).collect()),
        other => other,
    }
}

/// An export: the document, and the secrets left out of it.
#[derive(Debug, Clone)]
pub struct Export {
    pub toml: String,
    /// Secrets kept sealed and not written (each as its address's label).
    pub omitted: Vec<String>,
}

/// The whole store as one TOML document that [`plan_layered`] takes back.
/// A secret given as a reference is written as its reference; a sealed
/// one only when `stored` holds it opened (`include_secrets`), else it is
/// left out and named in the document's header.
pub fn export(
    stored: &[StoredSetting],
    version: i64,
    include_secrets: bool,
) -> Result<Export, String> {
    let mut doc = Map::new();
    let mut unset_platform = Vec::new();
    let mut unset_service: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut unset_node: BTreeMap<String, BTreeMap<String, Vec<Value>>> = BTreeMap::new();
    let mut omitted = Vec::new();
    let mut layers = Value::Object(Map::new());
    for s in stored {
        let value = match &s.value {
            SettingValue::Value(v) => v.clone(),
            SettingValue::Reference(r) => Value::String(r.clone()),
            SettingValue::Secret(v) if include_secrets => v.clone(),
            SettingValue::Secret(_) | SettingValue::Sealed => {
                omitted.push(s.address.label());
                continue;
            }
        };
        let a = &s.address;
        if value.is_null() {
            let key = Value::String(a.key.clone());
            match a.layer {
                Layer::Platform => unset_platform.push(key),
                Layer::Service => unset_service
                    .entry(a.service.clone())
                    .or_default()
                    .push(key),
                Layer::Node => unset_node
                    .entry(a.service.clone())
                    .or_default()
                    .entry(a.target.clone())
                    .or_default()
                    .push(key),
            }
            continue;
        }
        let value = without_nulls(value);
        let at = match a.layer {
            Layer::Platform => {
                ensure(&mut layers, &["platform"]);
                &mut layers["platform"]
            }
            Layer::Service => {
                ensure(&mut layers, &["service", &a.service]);
                &mut layers["service"][&a.service]
            }
            Layer::Node => {
                ensure(&mut layers, &["node", &a.service, &a.target]);
                &mut layers["node"][&a.service][&a.target]
            }
        };
        insert_at(at, &a.key, value);
    }
    let mut meta = Map::new();
    meta.insert("version".into(), Value::from(version));
    doc.insert("export".into(), Value::Object(meta));
    if let Value::Object(l) = layers {
        doc.extend(l);
    }
    if !unset_platform.is_empty() || !unset_service.is_empty() || !unset_node.is_empty() {
        let mut unset = Map::new();
        if !unset_platform.is_empty() {
            unset.insert("platform".into(), Value::Array(unset_platform));
        }
        if !unset_service.is_empty() {
            unset.insert(
                "service".into(),
                Value::Object(
                    unset_service
                        .into_iter()
                        .map(|(k, v)| (k, Value::Array(v)))
                        .collect(),
                ),
            );
        }
        if !unset_node.is_empty() {
            unset.insert(
                "node".into(),
                Value::Object(
                    unset_node
                        .into_iter()
                        .map(|(k, nodes)| {
                            (
                                k,
                                Value::Object(
                                    nodes
                                        .into_iter()
                                        .map(|(n, v)| (n, Value::Array(v)))
                                        .collect(),
                                ),
                            )
                        })
                        .collect(),
                ),
            );
        }
        doc.insert("unset".into(), Value::Object(unset));
    }
    let as_toml = toml::Value::try_from(Value::Object(doc))
        .map_err(|e| format!("the settings cannot be written as TOML: {e}"))?;
    let body = toml::to_string(&as_toml)
        .map_err(|e| format!("the settings cannot be written as TOML: {e}"))?;
    let mut header = format!(
        "# FCP settings at version {version} (docs/CONFIGURATION_IN_DATABASE.md §2.7).\n\
         # Import with `fcp-admin --import-settings <file>` or POST \
         /api/v1/system/settings/import.\n"
    );
    if !omitted.is_empty() {
        header.push_str("# Secrets left out, to be set again after an import:\n");
        for o in &omitted {
            header.push_str(&format!("#   {o}\n"));
        }
    }
    Ok(Export {
        toml: format!("{header}\n{body}"),
        omitted,
    })
}

fn ensure(doc: &mut Value, path: &[&str]) {
    let mut at = doc;
    for part in path {
        if !at.is_object() {
            *at = Value::Object(Map::new());
        }
        let Value::Object(map) = at else { return };
        at = map
            .entry(part.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if !at.is_object() {
        *at = Value::Object(Map::new());
    }
}

/// A TOML document as JSON, as the store keeps values: nothing in it
/// resolved (`${NAME}` and references stay as written).
pub fn parse_document(text: &str) -> Result<Value, String> {
    let parsed: toml::Value = toml::from_str(text).map_err(|e| format!("not TOML: {e}"))?;
    serde_json::to_value(parsed).map_err(|e| format!("not a configuration: {e}"))
}

/// Whether a document is an export ([`export`]) rather than a service's
/// file: its tables are layers.
pub fn is_layered(doc: &Value) -> bool {
    doc.as_object().is_some_and(|m| {
        !m.is_empty()
            && m.keys()
                .all(|k| ["export", "platform", "service", "node", "unset"].contains(&k.as_str()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::SystemTime;

    fn catalog() -> Catalog {
        Catalog::new().expect("the catalog")
    }

    fn stored(address: SettingAddress, value: SettingValue) -> StoredSetting {
        StoredSetting {
            address,
            value,
            version: 1,
            updated_by: "t".into(),
            updated_at: SystemTime::now(),
        }
    }

    #[test]
    fn every_config_section_is_a_table_of_its_service() {
        let c = catalog();
        for (svc, section, kind, key) in CONFIG_SECTIONS {
            let (service, _) = c
                .service(kind)
                .unwrap_or_else(|| panic!("{svc}/{section}: {kind} is not a service"));
            let settings = service.settings().unwrap();
            assert!(
                settings
                    .iter()
                    .any(|s| s.key.starts_with(&format!("{key}.")) || s.key == *key),
                "{svc}/{section}: {kind} has no `{key}`"
            );
        }
    }

    #[test]
    fn a_file_imports_what_differs_from_the_default_and_says_what_it_left_out() {
        let c = catalog();
        let doc = parse_document(
            r#"
            [storage]
            database_url = "postgres://x"
            [events]
            server_url = "http://events:8090"
            redis_channel = "x"
            auth_token = "${EVENTS_TOKEN}"
            [http]
            bind_address = "10.0.0.2:8081"
            [registrar]
            realm = "beta.example"
            "#,
        )
        .unwrap();
        let units = [Unit {
            kind: "call-manager",
            node: Some("cm-2"),
            doc: &doc,
            source: "the file of call-manager node cm-2".into(),
            shared_row: false,
        }];
        let p = plan(&c, &units, &[]);
        let addresses: Vec<String> = p.writes.iter().map(|w| w.address.label()).collect();
        assert!(
            addresses.contains(&"platform:events.server_url".to_string()),
            "{addresses:?}"
        );
        assert!(
            addresses.contains(&"node cm-2 (call-manager):http.bind_address".to_string()),
            "{addresses:?}"
        );
        let skipped: Vec<&str> = p.skipped.iter().map(|s| s.key.as_str()).collect();
        for key in [
            "storage.database_url",
            "events.redis_channel",
            "events.auth_token",
        ] {
            assert!(skipped.contains(&key), "{key}: {skipped:?}");
        }
        assert!(
            p.skipped.iter().any(|s| s.why.contains("bootstrap")),
            "{:?}",
            p.skipped
        );
        assert!(p.skipped.iter().any(|s| s.why.contains("environment")));
        assert!(p.invalid.is_empty(), "{:?}", p.invalid);
    }

    #[test]
    fn nodes_that_disagree_on_a_platform_setting_leave_the_first_and_a_conflict() {
        let c = catalog();
        let one = json!({"events": {"server_url": "http://a:8090"}, "http": {"bind_address": "10.0.0.1:8081"}});
        let two = json!({"events": {"server_url": "http://b:8090"}, "http": {"bind_address": "10.0.0.2:8081"}});
        let units = [
            Unit {
                kind: "call-manager",
                node: Some("cm-1"),
                doc: &one,
                source: "cm-1".into(),
                shared_row: false,
            },
            Unit {
                kind: "call-manager",
                node: Some("cm-2"),
                doc: &two,
                source: "cm-2".into(),
                shared_row: false,
            },
        ];
        let p = plan(&c, &units, &[]);
        let platform: Vec<&Proposed> = p
            .writes
            .iter()
            .filter(|w| w.address.layer == Layer::Platform)
            .collect();
        assert_eq!(platform.len(), 1);
        assert_eq!(
            platform[0].value,
            SettingValue::Value(json!("http://a:8090"))
        );
        assert_eq!(p.conflicts.len(), 1, "{:?}", p.conflicts);
        assert_eq!(p.conflicts[0].kept, Some(json!("http://a:8090")));
        assert_eq!(p.conflicts[0].seen, Some(json!("http://b:8090")));
        assert_eq!(p.conflicts[0].node.as_deref(), Some("cm-2"));
        // Per node: both kept.
        assert_eq!(
            p.writes
                .iter()
                .filter(|w| w.address.layer == Layer::Node)
                .count(),
            2
        );
        // Against the store: what is there stands, the same value is
        // unchanged.
        let existing = [stored(
            SettingAddress::platform("events.server_url"),
            SettingValue::Value(json!("http://b:8090")),
        )];
        let p = plan(&c, &units[1..], &existing);
        assert_eq!(p.unchanged.len(), 1);
        assert!(p.conflicts.is_empty());
    }

    #[test]
    fn a_secret_is_sealed_or_a_reference_and_its_conflict_has_no_values() {
        let c = catalog();
        let doc = json!({"events": {"auth_token": "gcp-sm://projects/p/secrets/s"}});
        let units = [Unit {
            kind: "call-manager",
            node: None,
            doc: &doc,
            source: "f".into(),
            shared_row: false,
        }];
        let p = plan(&c, &units, &[]);
        assert_eq!(
            p.writes[0].value,
            SettingValue::Reference("gcp-sm://projects/p/secrets/s".into())
        );
        let existing = [stored(
            SettingAddress::platform("events.auth_token"),
            SettingValue::Secret(json!("other")),
        )];
        let doc = json!({"events": {"auth_token": "mine"}});
        let units = [Unit {
            kind: "call-manager",
            node: None,
            doc: &doc,
            source: "f".into(),
            shared_row: false,
        }];
        let p = plan(&c, &units, &existing);
        assert!(p.writes.is_empty());
        assert_eq!(p.conflicts.len(), 1);
        assert!(p.conflicts[0].secret);
        assert_eq!(p.conflicts[0].kept, None);
        assert_eq!(p.conflicts[0].seen, None);
    }

    #[test]
    fn a_shared_row_gives_no_node_settings() {
        let c = catalog();
        let rows = [
            ConfigRow {
                service: "call-manager".into(),
                section: "b2bua".into(),
                tenant_id: "_system".into(),
                value: json!({"session_timer": {"enabled": false}}),
            },
            ConfigRow {
                service: "media".into(),
                section: "limits".into(),
                tenant_id: "_system".into(),
                value: json!({"max_sessions": 1}),
            },
            ConfigRow {
                service: "media".into(),
                section: "media".into(),
                tenant_id: "tenant-x".into(),
                value: json!({}),
            },
        ];
        let p = plan_config_rows(&c, &rows, &[]);
        assert!(
            p.skipped.iter().any(|s| s.key == "media/limits"),
            "{:?}",
            p.skipped
        );
        assert!(p.skipped.iter().any(|s| s.why.contains("tenant")));
        // A node key in a shared row is never taken.
        let rows = [ConfigRow {
            service: "media".into(),
            section: "media".into(),
            tenant_id: "_system".into(),
            value: json!({"rtp_port_start": 30000}),
        }];
        let p = plan_config_rows(&c, &rows, &[]);
        assert!(p.writes.iter().all(|w| w.address.layer != Layer::Node));
    }

    #[test]
    fn an_export_comes_back_as_it_was() {
        let c = catalog();
        let rows = vec![
            stored(
                SettingAddress::platform("events.server_url"),
                SettingValue::Value(json!("http://events:8090")),
            ),
            stored(
                SettingAddress::platform("events.auth_token"),
                SettingValue::Reference("gcp-sm://projects/p/secrets/s".into()),
            ),
            stored(
                SettingAddress::service("call-manager", "b2bua.session_timer.enabled"),
                SettingValue::Value(json!(false)),
            ),
            stored(
                SettingAddress::node("call-manager", "cm-2", "http.bind_address"),
                SettingValue::Value(json!("10.0.0.2:8081")),
            ),
            stored(
                SettingAddress::service("webrtc-gateway", "webrtc.turn_servers"),
                SettingValue::Secret(json!([{"uri": "turn:t", "username": "u", "password": "c"}])),
            ),
        ];
        let out = export(&rows, 7, false).unwrap();
        assert_eq!(
            out.omitted,
            vec!["service webrtc-gateway:webrtc.turn_servers"]
        );
        assert!(out.toml.contains("webrtc.turn_servers"), "{}", out.toml);
        let doc = parse_document(&out.toml).unwrap();
        assert!(is_layered(&doc));
        let p = plan_layered(&c, &doc, &[]);
        assert!(p.invalid.is_empty(), "{:?}", p.invalid);
        let mut got: Vec<(SettingAddress, SettingValue)> =
            p.writes.into_iter().map(|w| (w.address, w.value)).collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        let mut want: Vec<(SettingAddress, SettingValue)> = rows[..4]
            .iter()
            .map(|r| (r.address.clone(), r.value.clone()))
            .collect();
        want.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, want);
        // With the secrets, and back again into the store it came from:
        // nothing to change.
        let out = export(&rows, 7, true).unwrap();
        let doc = parse_document(&out.toml).unwrap();
        let p = plan_layered(&c, &doc, &rows);
        assert!(
            p.writes.is_empty(),
            "{:?} {:?} {}",
            p.writes,
            p.invalid,
            out.toml
        );
        assert_eq!(p.unchanged.len(), 5, "{:?} {}", p.invalid, out.toml);
        // A value set to none survives as [unset].
        let none = vec![stored(
            SettingAddress::service("call-manager", "storage.registration_backend"),
            SettingValue::Value(Value::Null),
        )];
        let out = export(&none, 1, false).unwrap();
        let p = plan_layered(&c, &parse_document(&out.toml).unwrap(), &[]);
        assert_eq!(p.writes.len(), 1, "{}", out.toml);
        assert_eq!(p.writes[0].value, SettingValue::Value(Value::Null));
    }

    #[test]
    fn a_layered_document_is_held_to_the_layers() {
        let c = catalog();
        let doc = parse_document(
            r#"
            [platform.http]
            bind_address = "0.0.0.0:1"
            [service.call-manager.events]
            server_url = "http://e"
            [service.nobody]
            a = 1
            "#,
        )
        .unwrap();
        let p = plan_layered(&c, &doc, &[]);
        assert!(p.writes.is_empty(), "{:?}", p.writes);
        assert_eq!(p.invalid.len(), 3, "{:?}", p.invalid);
    }

    #[test]
    fn an_import_a_service_refuses_is_refused_or_left_out() {
        let c = catalog();
        let writes = vec![
            Proposed {
                address: SettingAddress::service("admin", "api.auth_enabled"),
                value: SettingValue::Value(json!(false)),
                source: "f".into(),
                lifeline: true,
            },
            Proposed {
                address: SettingAddress::service("admin", "api.bind_address"),
                value: SettingValue::Value(json!("0.0.0.0:8080")),
                source: "f".into(),
                lifeline: true,
            },
            Proposed {
                address: SettingAddress::platform("events.server_url"),
                value: SettingValue::Value(json!("http://e:8090")),
                source: "f".into(),
                lifeline: false,
            },
        ];
        let err = validate_import(&c, &[], writes.clone(), true, false).unwrap_err();
        assert!(err.contains("admin"), "{err}");
        let (kept, dropped) = validate_import(&c, &[], writes, false, false).unwrap();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(dropped.len(), 2, "{dropped:?}");
    }

    /// The call manager's shipped seeds (C5) are imported whole as a
    /// node's own file, which leaves the HTTP token on a public bind to
    /// the node's pins; a change made at the admin is still refused.
    #[test]
    fn the_shipped_call_manager_seeds_import_whole() {
        let c = catalog();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for seed in [
            "deploy/docker-compose/configs/settings/fcp-call-manager.toml",
            "deploy/docker-compose/site/configs/settings/fcp-call-manager.toml",
            "fcp-call-manager-local.settings.toml",
        ] {
            let text = std::fs::read_to_string(root.join(seed)).expect(seed);
            let doc = parse_document(&text).expect(seed);
            let units = [Unit {
                kind: "call-manager",
                node: Some("cm-1"),
                doc: &doc,
                source: seed.into(),
                shared_row: false,
            }];
            let p = plan(&c, &units, &[]);
            assert!(p.invalid.is_empty(), "{seed}: {:?}", p.invalid);
            assert!(!p.writes.is_empty(), "{seed}");
            if seed.starts_with("deploy/docker-compose/configs") {
                // Its public HTTP bind has no token in the store: refused
                // as a change at the admin would be.
                let err = validate_import(&c, &[], p.writes.clone(), true, false).unwrap_err();
                assert!(err.contains("http.api_token"), "{err}");
            }
            let (_, dropped) = validate_import(&c, &[], p.writes, true, true)
                .unwrap_or_else(|e| panic!("{seed}: {e}"));
            assert!(dropped.is_empty(), "{seed}: {dropped:?}");
        }
    }

    /// The SBC's, presence server's and registrar's shipped seeds (C6) are
    /// imported whole as a node's own file; a public HTTP bind without a
    /// token is left to the node's pins, and refused as a change at the
    /// admin.
    #[test]
    fn the_shipped_c6_seeds_import_whole() {
        let c = catalog();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (kind, seed, public_http) in [
            (
                "sbc",
                "deploy/docker-compose/configs/settings/fcp-sbc.toml",
                false,
            ),
            ("sbc", "fcp-sbc-local.settings.toml", false),
            (
                "presence",
                "deploy/docker-compose/configs/settings/fcp-presence-server.toml",
                true,
            ),
            ("presence", "fcp-presence-local.settings.toml", false),
            (
                "registrar",
                "deploy/docker-compose/configs/settings/fcp-registrar.toml",
                true,
            ),
        ] {
            let text = std::fs::read_to_string(root.join(seed)).expect(seed);
            let doc = parse_document(&text).expect(seed);
            let units = [Unit {
                kind,
                node: Some("node-1"),
                doc: &doc,
                source: seed.into(),
                shared_row: false,
            }];
            let p = plan(&c, &units, &[]);
            assert!(p.invalid.is_empty(), "{seed}: {:?}", p.invalid);
            assert!(!p.writes.is_empty(), "{seed}");
            if public_http {
                let err = validate_import(&c, &[], p.writes.clone(), true, false).unwrap_err();
                assert!(err.contains("api_token"), "{seed}: {err}");
            }
            let (_, dropped) = validate_import(&c, &[], p.writes, true, true)
                .unwrap_or_else(|e| panic!("{seed}: {e}"));
            assert!(dropped.is_empty(), "{seed}: {dropped:?}");
        }
    }

    /// The conference server's, IVR's, voicemail server's, media server's
    /// and WebRTC gateway's shipped seeds (C7) are imported whole as a
    /// node's own file; the token their public HTTP binds need is left to
    /// the node's pins, and refused as a change at the admin.
    #[test]
    fn the_shipped_c7_seeds_import_whole() {
        let c = catalog();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let compose = "deploy/docker-compose/configs/settings/";
        for (kind, seed, needs_pin) in [
            (
                "conference",
                format!("{compose}fcp-conference-server.toml"),
                Some("auth_token"),
            ),
            (
                "conference",
                format!("{compose}fcp-conference-server.gpu.toml"),
                Some("auth_token"),
            ),
            (
                "conference",
                "fcp-conference-local.settings.toml".to_string(),
                None,
            ),
            ("ivr", format!("{compose}fcp-ivr.toml"), Some("api_token")),
            ("ivr", "fcp-ivr-local.settings.toml".to_string(), None),
            (
                "voicemail",
                format!("{compose}fcp-voicemail-server.toml"),
                Some("api_token"),
            ),
            (
                "voicemail",
                "fcp-voicemail-local.settings.toml".to_string(),
                None,
            ),
            (
                "media",
                format!("{compose}fcp-media-server.toml"),
                // No token is refused with or without the seed: a change
                // that leaves a problem as it was is not refused for it.
                None,
            ),
            ("media", "fcp-media-local.settings.toml".to_string(), None),
            (
                "webrtc-gateway",
                format!("{compose}fcp-webrtc-gw.toml"),
                // No token is refused with or without the seed: a change
                // that leaves a problem as it was is not refused for it.
                None,
            ),
            (
                "webrtc-gateway",
                "fcp-webrtc-gw-local.settings.toml".to_string(),
                None,
            ),
        ] {
            let seed = seed.as_str();
            let text = std::fs::read_to_string(root.join(seed)).expect(seed);
            let doc = parse_document(&text).expect(seed);
            let units = [Unit {
                kind,
                node: Some("node-1"),
                doc: &doc,
                source: seed.into(),
                shared_row: false,
            }];
            let p = plan(&c, &units, &[]);
            assert!(p.invalid.is_empty(), "{seed}: {:?}", p.invalid);
            assert!(!p.writes.is_empty(), "{seed}");
            if let Some(token) = needs_pin {
                let err = validate_import(&c, &[], p.writes.clone(), true, false).unwrap_err();
                assert!(err.contains(token), "{seed}: {err}");
            }
            let (_, dropped) = validate_import(&c, &[], p.writes, true, true)
                .unwrap_or_else(|e| panic!("{seed}: {e}"));
            assert!(dropped.is_empty(), "{seed}: {dropped:?}");
        }
    }

    /// The API gateway's, jobs', backup's, TTS server's, events server's and
    /// link's shipped seeds (C8) are imported whole as a node's own file; a
    /// token a public bind needs is left to the node's pins, and refused as
    /// a change at the admin.
    #[test]
    fn the_shipped_c8_seeds_import_whole() {
        let c = catalog();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let compose = "deploy/docker-compose/configs/settings/";
        let site = "deploy/docker-compose/site/configs/settings/";
        for (kind, seed, needs_pin) in [
            (
                "api-gateway",
                format!("{compose}fcp-api-gateway.toml"),
                None,
            ),
            (
                "api-gateway",
                "fcp-api-gateway-local.settings.toml".to_string(),
                None,
            ),
            ("jobs", format!("{compose}fcp-jobs.toml"), None),
            ("jobs", "fcp-jobs-local.settings.toml".to_string(), None),
            ("backup", format!("{compose}fcp-backup.toml"), None),
            ("backup", format!("{site}fcp-backup.toml"), None),
            ("tts", format!("{compose}fcp-tts-server.toml"), None),
            ("tts", "fcp-tts-local.settings.toml".to_string(), None),
            ("events", format!("{compose}fcp-events-server.toml"), None),
            (
                "events",
                "fcp-events-server-local.settings.toml".to_string(),
                None,
            ),
            ("link", format!("{site}fcp-link.toml"), None::<&str>),
        ] {
            let seed = seed.as_str();
            let text = std::fs::read_to_string(root.join(seed)).expect(seed);
            let doc = parse_document(&text).expect(seed);
            let units = [Unit {
                kind,
                node: Some("node-1"),
                doc: &doc,
                source: seed.into(),
                shared_row: false,
            }];
            let p = plan(&c, &units, &[]);
            assert!(p.invalid.is_empty(), "{seed}: {:?}", p.invalid);
            assert!(!p.writes.is_empty(), "{seed}");
            if let Some(token) = needs_pin {
                let err = validate_import(&c, &[], p.writes.clone(), true, false).unwrap_err();
                assert!(err.contains(token), "{seed}: {err}");
            }
            let (_, dropped) = validate_import(&c, &[], p.writes, true, true)
                .unwrap_or_else(|e| panic!("{seed}: {e}"));
            assert!(dropped.is_empty(), "{seed}: {dropped:?}");
        }
    }

    #[test]
    fn the_shipped_c8b_admin_seeds_import_whole() {
        let c = catalog();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (seed, needs_pin) in [
            // The link's certificate is the node's own, beside its token
            // a pin: the admin's own check at its start has both.
            (
                "deploy/docker-compose/configs/settings/fcp-admin.toml",
                Some("link.cert"),
            ),
            (
                "deploy/docker-compose/site/configs/settings/fcp-admin.toml",
                Some("api.auth_token"),
            ),
            ("fcp-admin-local.settings.toml", None),
        ] {
            // `${NAME}` in a seed is the environment's at the first start.
            let text = std::fs::read_to_string(root.join(seed))
                .expect(seed)
                .replace("${HOST_IP}", "192.0.2.10")
                .replace("${FCP_CLOUD_ADMIN_URL}", "https://cloud.example");
            let doc = parse_document(&text).expect(seed);
            let units = [Unit {
                kind: "admin",
                node: Some("admin-1"),
                doc: &doc,
                source: seed.into(),
                shared_row: false,
            }];
            let p = plan(&c, &units, &[]);
            assert!(p.invalid.is_empty(), "{seed}: {:?}", p.invalid);
            assert!(p.skipped.is_empty(), "{seed}: {:?}", p.skipped);
            assert!(!p.writes.is_empty(), "{seed}");
            if let Some(token) = needs_pin {
                let err = validate_import(&c, &[], p.writes.clone(), true, false).unwrap_err();
                assert!(err.contains(token), "{seed}: {err}");
            }
            let (_, dropped) = validate_import(&c, &[], p.writes, true, true)
                .unwrap_or_else(|e| panic!("{seed}: {e}"));
            assert!(dropped.is_empty(), "{seed}: {dropped:?}");
        }
    }

    /// The compose stack's seeds, imported together as its first start
    /// does, never disagree on a platform key: the first would stand and
    /// the others' nodes would run on it. An address that differs by
    /// network (the host's or the bridge's) is pinned by the environment
    /// of the side that differs, not seeded (v0.25.781: the events
    /// server's URL).
    #[test]
    fn the_shipped_compose_seeds_agree_on_every_platform_key() {
        let c = catalog();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let seeds = [
            ("admin", "fcp-admin.toml"),
            ("api-gateway", "fcp-api-gateway.toml"),
            ("backup", "fcp-backup.toml"),
            ("call-manager", "fcp-call-manager.toml"),
            ("conference", "fcp-conference-server.toml"),
            ("events", "fcp-events-server.toml"),
            ("ivr", "fcp-ivr.toml"),
            ("jobs", "fcp-jobs.toml"),
            ("media", "fcp-media-server.toml"),
            ("presence", "fcp-presence-server.toml"),
            ("registrar", "fcp-registrar.toml"),
            ("sbc", "fcp-sbc.toml"),
            ("tts", "fcp-tts-server.toml"),
            ("voicemail", "fcp-voicemail-server.toml"),
            ("webrtc-gateway", "fcp-webrtc-gw.toml"),
        ];
        let docs: Vec<(&str, String, Value)> = seeds
            .iter()
            .map(|(kind, file)| {
                let path = format!("deploy/docker-compose/configs/settings/{file}");
                let text = std::fs::read_to_string(root.join(&path))
                    .expect(&path)
                    .replace("${HOST_IP}", "192.0.2.10");
                let doc = parse_document(&text).expect(&path);
                (*kind, path, doc)
            })
            .collect();
        let nodes: Vec<String> = seeds.iter().map(|(k, _)| format!("{k}-1")).collect();
        let units: Vec<Unit<'_>> = docs
            .iter()
            .zip(&nodes)
            .map(|((kind, path, doc), node)| Unit {
                kind,
                node: Some(node),
                doc,
                source: path.clone(),
                shared_row: false,
            })
            .collect();
        let p = plan(&c, &units, &[]);
        assert!(p.conflicts.is_empty(), "{:#?}", p.conflicts);
    }

    #[test]
    fn a_shared_key_is_one_platform_row_read_under_each_name() {
        let c = catalog();
        // The events server's file names the signing key its own way: it
        // goes to the shared name, where the admin's file already put one.
        let admin = parse_document(
            "[api.session]\nsigning_key = \"a-signing-key-of-thirty-two-chars-or-more\"\n\
             [api.provisioning]\npublic_url = \"https://pbx.example.com\"\n",
        )
        .unwrap();
        let events = parse_document(
            "[auth]\nsession_signing_key = \"another-key-of-thirty-two-characters!!\"\n\
             [voicemail_email]\npublic_url = \"https://pbx.example.com\"\n",
        )
        .unwrap();
        let p = plan(
            &c,
            &[
                Unit {
                    kind: "admin",
                    node: Some("admin-1"),
                    doc: &admin,
                    source: "admin".into(),
                    shared_row: false,
                },
                Unit {
                    kind: "events",
                    node: Some("events-1"),
                    doc: &events,
                    source: "events".into(),
                    shared_row: false,
                },
            ],
            &[],
        );
        let written: Vec<String> = p.writes.iter().map(|w| w.address.label()).collect();
        assert!(
            written.contains(&SettingAddress::platform("api.session.signing_key").label()),
            "{written:?}"
        );
        assert!(
            written.contains(&SettingAddress::platform("api.sso.public_url").label()),
            "{written:?}"
        );
        assert!(!written
            .iter()
            .any(|w| w.contains("auth.session_signing_key")));
        // The events server's key disagrees: a conflict, its value unshown.
        assert_eq!(p.conflicts.len(), 1, "{:?}", p.conflicts);
        assert_eq!(p.conflicts[0].address.key, "api.session.signing_key");
        assert!(p.conflicts[0].secret && p.conflicts[0].seen.is_none());
        // The same URL from both files is unchanged, not a conflict.
        assert!(p.unchanged.iter().any(|a| a.key == "api.sso.public_url"));
        // Each service reads the one row under its own name.
        let rows = [Row {
            address: SettingAddress::platform("api.sso.public_url"),
            value: serde_json::json!("https://pbx.example.com"),
        }];
        let (events_service, events_keys) = c.service("events").unwrap();
        let r = store::resolve(events_service, events_keys, &rows, Some("events-1"));
        assert_eq!(
            value_at(&r.config, "voicemail_email.public_url"),
            Some(&serde_json::json!("https://pbx.example.com"))
        );
        let (admin_service, admin_keys) = c.service("admin").unwrap();
        let r = store::resolve(admin_service, admin_keys, &rows, Some("admin-1"));
        assert_eq!(
            value_at(&r.config, "api.provisioning.public_url"),
            value_at(&r.config, "api.sso.public_url")
        );
        // The other names are refused at the platform, naming the shared one.
        let err = c
            .resolve_address(&SettingAddress::platform("auth.session_signing_key"))
            .unwrap_err();
        assert!(err.contains("api.session.signing_key"), "{err}");
        // A change to the shared key is checked as the events server too.
        let applies: Vec<(&str, &str)> = c
            .resolve_address(&SettingAddress::platform("api.session.signing_key"))
            .unwrap()
            .iter()
            .map(|(s, k)| (s.kind, k.key.as_str()))
            .collect();
        assert!(applies.contains(&("events", "auth.session_signing_key")));
        assert!(applies.contains(&("admin", "api.session.signing_key")));
    }
}
