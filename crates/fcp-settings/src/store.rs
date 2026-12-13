//! What the settings store takes, and what a service resolves to from its
//! rows (`docs/CONFIGURATION_IN_DATABASE.md` §2.2, §2.4, §2.8, C2a).
//!
//! Pure: rows in, a configuration out. The admin keeps the rows
//! (`fcp_core::settings`), and nothing here reaches a database.
//!
//! **Which keys.** Every setting marked `live` or `restart`, by its catalog
//! key. A list or table of tables (`[[webrtc.turn_servers]]`) is stored
//! whole, under the key that holds it (`webrtc.turn_servers`), since its
//! entries have no key of their own. Bootstrap, never-read and content keys
//! are refused, and so is a key the catalog does not have.
//!
//! **Which layers a scope allows.**
//! - `platform`: the platform layer only. One value for the deployment: it
//!   is never set per kind or per node.
//! - `service`: the service layer only. A per-kind value has nothing to
//!   say per node, and at the platform layer it would mean every kind
//!   sharing the key's name, which is not what `service` says.
//! - `node`: the service layer, as the kind's default, and the node layer.
//!
//! **Platform keys across services.** A platform value is written once,
//! under its key with no service, and applies to every service whose
//! catalog has the same key as a platform setting: `events.auth_token` is
//! one token for the six services that call the events server. It must
//! type-check and validate in each of them.
//!
//! **Resolution.** The code's default, then the platform's value, the
//! kind's, the node's. Pins (a node's file and environment) are C3.

use crate::catalog::{Apply, Scope, Service, Setting, Takes};
use fcp_core::settings::{Layer, SettingAddress};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A key the store takes for a service.
#[derive(Debug, Clone, Serialize)]
pub struct StoreKey {
    pub key: String,
    pub description: String,
    pub scope: Scope,
    /// `live` or `restart` (with its reason).
    pub apply: Apply,
    pub secret: bool,
    pub format: Option<String>,
    pub default: Option<Value>,
    pub kind: String,
    /// A list or table of tables, stored whole.
    pub collection: bool,
    /// The value's JSON Schema, `$ref`s into the service's `$defs`.
    #[serde(skip)]
    pub schema: Value,
}

impl StoreKey {
    /// The layers this key may be set at.
    pub fn layers(&self) -> &'static [Layer] {
        layers_for(self.scope)
    }
}

/// The layers a scope may be set at.
pub fn layers_for(scope: Scope) -> &'static [Layer] {
    match scope {
        Scope::Platform => &[Layer::Platform],
        Scope::Service => &[Layer::Service],
        Scope::Node => &[Layer::Service, Layer::Node],
    }
}

fn storable(apply: &Apply) -> bool {
    matches!(apply, Apply::Live(_) | Apply::Restart(_))
}

/// The key of the outermost list or table of tables `key` is inside, if
/// any: `webrtc.turn_servers` for `webrtc.turn_servers[].uri`.
fn collection_of(key: &str) -> Option<&str> {
    let mut offset = 0;
    for part in key.split('.') {
        if let Some(name) = part.strip_suffix("[]") {
            return Some(&key[..offset + name.len()]);
        }
        if part == "*" {
            return Some(&key[..offset.saturating_sub(1)]);
        }
        offset += part.len() + 1;
    }
    None
}

/// Every key the store takes for `service`, in the catalog's order. An
/// error is the catalog's own problems, which its test refuses.
pub fn store_keys(service: &Service) -> Result<Vec<StoreKey>, String> {
    let settings = service.settings().map_err(|p| p.join("; "))?;
    let collections: BTreeMap<String, Value> = service
        .collections()
        .into_iter()
        .filter(|c| !c.key.contains("[]") && !c.key.contains('*'))
        .map(|c| (c.key, c.schema))
        .collect();
    let mut keys = Vec::new();
    let mut grouped: BTreeMap<String, Vec<&Setting>> = BTreeMap::new();
    for s in &settings {
        match collection_of(&s.key) {
            Some(c) => grouped.entry(c.to_string()).or_default().push(s),
            None if storable(&s.apply) => keys.push(StoreKey {
                key: s.key.clone(),
                description: s.description.clone(),
                scope: s.scope.ok_or_else(|| format!("{}: no scope", s.key))?,
                apply: s.apply.clone(),
                secret: s.secret,
                format: s.format.clone(),
                default: s.default.clone(),
                kind: s.kind.clone(),
                collection: false,
                schema: s.schema.clone(),
            }),
            None => {}
        }
    }
    for (key, entries) in grouped {
        let stored: Vec<&&Setting> = entries.iter().filter(|s| storable(&s.apply)).collect();
        let Some(first) = stored.first() else {
            continue;
        };
        let scope = first
            .scope
            .ok_or_else(|| format!("{}: no scope", first.key))?;
        if let Some(other) = stored.iter().find(|s| s.scope != Some(scope)) {
            return Err(format!(
                "{key}: its entries' settings disagree on scope ({} and {}), and the \
                 store keeps the whole list under one",
                first.key, other.key
            ));
        }
        let apply = stored
            .iter()
            .find_map(|s| match &s.apply {
                Apply::Restart(why) => Some(Apply::Restart(why.clone())),
                _ => None,
            })
            .or_else(|| {
                stored.iter().find_map(|s| {
                    matches!(s.apply, Apply::Live(Takes::ForNew(_))).then(|| s.apply.clone())
                })
            })
            .unwrap_or(Apply::LIVE);
        let schema = collections.get(&key).cloned().unwrap_or(Value::Bool(true));
        keys.push(StoreKey {
            description: format!(
                "Every entry, as a whole list: {}",
                stored
                    .iter()
                    .map(|s| format!("`{}` ({})", s.key, s.description.trim_end_matches('.')))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            key,
            scope,
            apply,
            secret: stored.iter().any(|s| s.secret),
            format: None,
            default: None,
            kind: "list of tables".into(),
            collection: true,
            schema,
        });
    }
    Ok(keys)
}

/// Why the store refuses a key of `service` that is not one of its
/// [`store_keys`].
pub fn refused(service: &Service, key: &str) -> String {
    let kind = service.kind;
    let found = service
        .settings()
        .unwrap_or_default()
        .into_iter()
        .find(|s| s.key == key);
    match found.map(|s| s.apply) {
        Some(Apply::Bootstrap) => format!(
            "{kind}: `{key}` is bootstrap: it is read before the database is reached, \
             so it stays in the node's file or environment"
        ),
        Some(Apply::Unused(why)) => format!("{kind}: `{key}` is never read ({why})"),
        Some(Apply::Content(to)) => {
            format!("{kind}: `{key}` holds records, which are not settings: they go to {to}")
        }
        _ => match collection_of(key) {
            Some(c) => format!("{kind}: `{key}` is an entry of a list: set `{c}`, the whole list"),
            None => format!("{kind}: `{key}` is not a setting"),
        },
    }
}

/// A key of a service's file the store does not take, and why: what the
/// page lists beside the settings so a search finds it (C4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotStored {
    /// The key, or the list or table of tables holding it.
    pub key: String,
    pub description: String,
    /// `bootstrap`, `never_read` or `content`.
    pub mode: &'static str,
    /// Why, in a sentence.
    pub why: String,
}

/// Every key of `service` the store does not take, in the catalog's order:
/// bootstrap, never-read and content keys. A list's entries are named by
/// the list, once.
pub fn not_stored(service: &Service, stored: &[StoreKey]) -> Vec<NotStored> {
    let taken: BTreeSet<&str> = stored.iter().map(|k| k.key.as_str()).collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for s in service.settings().unwrap_or_default() {
        let key = collection_of(&s.key).unwrap_or(&s.key).to_string();
        if taken.contains(key.as_str()) || seen.contains(&key) {
            continue;
        }
        let (mode, why) = match &s.apply {
            Apply::Bootstrap => (
                "bootstrap",
                "Read before the database is reached: it stays in the node's file or \
                 environment."
                    .to_string(),
            ),
            Apply::Unused(why) => ("never_read", format!("Never read: {why}.")),
            Apply::Content(to) => (
                "content",
                format!("Records, not settings: they go to {to}."),
            ),
            Apply::Live(_) | Apply::Restart(_) => continue,
        };
        seen.insert(key.clone());
        out.push(NotStored {
            description: if key == s.key {
                s.description.clone()
            } else {
                format!("Entries of `{key}`: {}", s.description)
            },
            key,
            mode,
            why: why.replace("..", "."),
        });
    }
    out
}

/// Keys several services read under names of their own that are one
/// platform setting (`docs/CONFIGURATION_IN_DATABASE.md` §2.10, C8b): each
/// is stored once, under the first name, and every service reads that row
/// under its own. Writing one of the other names at the platform is refused
/// with the name to set.
pub const SHARED_KEYS: &[(&str, &[(&str, &str)])] = &[
    (
        "api.session.signing_key",
        &[("events", "auth.session_signing_key")],
    ),
    (
        "api.session.previous_signing_keys",
        &[("events", "auth.previous_session_signing_keys")],
    ),
    (
        "api.sso.public_url",
        &[
            ("admin", "api.provisioning.public_url"),
            ("events", "voicemail_email.public_url"),
            ("link", "voicemail_email.public_url"),
        ],
    ),
];

/// The name `kind`'s platform key `key` is stored under: the shared name
/// when it is one of [`SHARED_KEYS`], else its own.
pub fn platform_name<'a>(kind: &str, key: &'a str) -> &'a str {
    SHARED_KEYS
        .iter()
        .find(|(_, also)| also.iter().any(|(k, n)| *k == kind && *n == key))
        .map(|(shared, _)| *shared)
        .unwrap_or(key)
}

/// The shared name a key is read as by some service, when it is one.
pub fn shared_name_of(key: &str) -> Option<&'static str> {
    SHARED_KEYS
        .iter()
        .find(|(_, also)| also.iter().any(|(_, n)| *n == key))
        .map(|(shared, _)| *shared)
}

/// The catalog the store checks against: each service with its keys.
pub struct Catalog {
    pub services: Vec<(Service, Vec<StoreKey>)>,
}

impl Catalog {
    pub fn new() -> Result<Self, String> {
        let mut services = Vec::new();
        for s in crate::services() {
            let keys = store_keys(&s).map_err(|e| format!("{}: {e}", s.kind))?;
            services.push((s, keys));
        }
        Ok(Self { services })
    }

    pub fn service(&self, kind: &str) -> Option<&(Service, Vec<StoreKey>)> {
        self.services.iter().find(|(s, _)| s.kind == kind)
    }

    /// The services a platform key applies to, with the key as each has
    /// it: a shared key ([`SHARED_KEYS`]) under each name it is read by,
    /// so one service may be there twice.
    pub fn platform_key(&self, key: &str) -> Vec<(&Service, &StoreKey)> {
        self.services
            .iter()
            .flat_map(|(s, keys)| {
                keys.iter()
                    .filter(move |k| {
                        k.scope == Scope::Platform && platform_name(s.kind, &k.key) == key
                    })
                    .map(move |k| (s, k))
            })
            .collect()
    }

    /// What an address names: the services it applies to and the key as
    /// each has it; refused when the layer, service or key is not one the
    /// store takes.
    pub fn resolve_address(
        &self,
        address: &SettingAddress,
    ) -> Result<Vec<(&Service, &StoreKey)>, String> {
        address.check()?;
        match address.layer {
            Layer::Platform => {
                let found = self.platform_key(&address.key);
                if !found.is_empty() {
                    return Ok(found);
                }
                if let Some(shared) = shared_name_of(&address.key) {
                    return Err(format!(
                        "`{}` is the platform's `{shared}`, one setting read by every \
                         service that has it: set `{shared}`",
                        address.key
                    ));
                }
                // Say why: the key is another scope's, or not storable.
                let mut why = Vec::new();
                for (s, keys) in &self.services {
                    if let Some(k) = keys.iter().find(|k| k.key == address.key) {
                        why.push(format!(
                            "{}: `{}` is a {} setting, set per {}",
                            s.kind,
                            k.key,
                            scope_name(k.scope),
                            layer_names(k.layers())
                        ));
                    } else if s
                        .settings()
                        .unwrap_or_default()
                        .iter()
                        .any(|x| x.key == address.key)
                    {
                        why.push(refused(s, &address.key));
                    }
                }
                if why.is_empty() {
                    Err(format!(
                        "`{}` is not a platform setting of any service",
                        address.key
                    ))
                } else {
                    Err(why.join("; "))
                }
            }
            Layer::Service | Layer::Node => {
                let (service, keys) = self
                    .service(&address.service)
                    .ok_or_else(|| format!("{} is not a service", address.service))?;
                let key = keys
                    .iter()
                    .find(|k| k.key == address.key)
                    .ok_or_else(|| refused(service, &address.key))?;
                if !key.layers().contains(&address.layer) {
                    return Err(format!(
                        "{}: `{}` is a {} setting: it is set per {}, not per {}",
                        service.kind,
                        key.key,
                        scope_name(key.scope),
                        layer_names(key.layers()),
                        address.layer.as_str()
                    ));
                }
                Ok(vec![(service, key)])
            }
        }
    }
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Platform => "platform",
        Scope::Service => "service",
        Scope::Node => "node",
    }
}

fn layer_names(layers: &[Layer]) -> String {
    layers
        .iter()
        .map(|l| match l {
            Layer::Platform => "platform",
            Layer::Service => "service",
            Layer::Node => "node",
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// Check a value against the key's schema. A secret's value is not
/// repeated in the message.
pub fn check_value(service: &Service, key: &StoreKey, value: &Value) -> Result<(), String> {
    let mut schema = match &key.schema {
        Value::Object(o) => o.clone(),
        Value::Bool(true) => return Ok(()),
        other => {
            let mut m = Map::new();
            m.insert("allOf".into(), Value::Array(vec![other.clone()]));
            m
        }
    };
    schema.insert("$defs".into(), Value::Object(service.defs()));
    let validator = jsonschema::validator_for(&Value::Object(schema))
        .map_err(|e| format!("{}: `{}`: its schema: {e}", service.kind, key.key))?;
    let problems: Vec<String> = validator
        .iter_errors(value)
        .map(|e| {
            let at = e.instance_path().to_string();
            let what = if key.secret {
                e.masked().to_string()
            } else {
                e.to_string()
            };
            if at.is_empty() {
                what
            } else {
                format!("{at}: {what}")
            }
        })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{}: `{}` must be {}: {}",
            service.kind,
            key.key,
            key.kind,
            problems.join("; ")
        ))
    }
}

/// A row as resolution takes it: where it is set and its value (a
/// secret's opened value or its reference's text).
#[derive(Debug, Clone)]
pub struct Row {
    pub address: SettingAddress,
    pub value: Value,
}

/// Where a value a service resolves to came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Source {
    pub layer: Layer,
    /// Empty for the platform, else the kind or the node's id.
    pub target: String,
}

/// A service's configuration as resolved for its kind, or one of its
/// nodes: the file as the store would write it, and each stored key's
/// source.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub config: Value,
    pub sources: BTreeMap<String, Source>,
}

/// Resolve `service`'s rows, for the kind (`node` none) or one node: the
/// platform's values of its platform keys, then its kind's, then the
/// node's. A key not set at any layer is left out: the struct's default
/// stands.
pub fn resolve(service: &Service, keys: &[StoreKey], rows: &[Row], node: Option<&str>) -> Resolved {
    let known: BTreeMap<&str, &StoreKey> = keys.iter().map(|k| (k.key.as_str(), k)).collect();
    let mut chosen: BTreeMap<String, (u8, &Row)> = BTreeMap::new();
    for row in rows {
        let a = &row.address;
        // A platform row is read under every name the service has for it
        // (a shared key under its own); the others by the key itself.
        let named: Vec<&StoreKey> = match a.layer {
            Layer::Platform => keys
                .iter()
                .filter(|k| {
                    k.scope == Scope::Platform && platform_name(service.kind, &k.key) == a.key
                })
                .collect(),
            _ => known.get(a.key.as_str()).copied().into_iter().collect(),
        };
        for key in named {
            let rank = match a.layer {
                Layer::Platform => 1,
                Layer::Service if a.service == service.kind => 2,
                Layer::Node if a.service == service.kind && Some(a.target.as_str()) == node => 3,
                _ => continue,
            };
            if !key.layers().contains(&a.layer) {
                continue;
            }
            match chosen.get(&key.key) {
                Some((have, _)) if *have >= rank => {}
                _ => {
                    chosen.insert(key.key.clone(), (rank, row));
                }
            }
        }
    }
    let mut config = Value::Object(Map::new());
    let mut sources = BTreeMap::new();
    for (key, (_, row)) in chosen {
        insert(&mut config, &key, row.value.clone());
        sources.insert(
            key,
            Source {
                layer: row.address.layer,
                target: row.address.target.clone(),
            },
        );
    }
    Resolved { config, sources }
}

/// Put `value` at the dotted `key` of `config`.
fn insert(config: &mut Value, key: &str, value: Value) {
    let mut at = config;
    let parts: Vec<&str> = key.split('.').collect();
    for (i, part) in parts.iter().enumerate() {
        let Value::Object(map) = at else {
            return;
        };
        if i + 1 == parts.len() {
            map.insert(part.to_string(), value);
            return;
        }
        at = map
            .entry(part.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !at.is_object() {
            *at = Value::Object(Map::new());
        }
    }
}

/// The views a change could alter for `service`: each node that has values
/// of its own, and each node of the kind the admin knows (`known`: its id
/// and beacon kind), which runs on the kind's values where it has none of
/// its own. The kind's values alone (`None`) are a view only while no node
/// of the kind is known or has values: a configuration no node runs is not
/// refused for what only a node's own values give it, such as its
/// listeners' addresses or certificate.
fn views<'a>(
    service: &Service,
    rows: impl Iterator<Item = &'a Row>,
    known: Option<&[(String, String)]>,
) -> Vec<Option<String>> {
    let mut nodes: BTreeSet<String> = rows
        .filter(|r| r.address.layer == Layer::Node && r.address.service == service.kind)
        .map(|r| r.address.target.clone())
        .collect();
    let Some(known) = known else {
        return std::iter::once(None)
            .chain(nodes.into_iter().map(Some))
            .collect();
    };
    nodes.extend(
        known
            .iter()
            .filter(|(_, kind)| kind_of_beacon(kind) == service.kind)
            .map(|(id, _)| id.clone()),
    );
    if nodes.is_empty() {
        return vec![None];
    }
    nodes.into_iter().map(Some).collect()
}

/// Check that the rows after a change resolve, for every service the
/// change touches and for its kind and each node with values of its own,
/// to a configuration the service takes: deserialized into its struct and
/// put through its startup checks.
///
/// The store holds no bootstrap keys and no pins, which each node keeps in
/// its own file, so a configuration resolved from the store alone may
/// already be refused for want of one (the backup service's database URL).
/// A change is refused when it makes a refusal, or a different one: a
/// refusal the rows before it already had is not the change's doing.
pub fn validate_change(
    catalog: &Catalog,
    touched: &BTreeSet<String>,
    before: &[Row],
    after: &[Row],
) -> Result<(), String> {
    validate_change_as(catalog, touched, before, after, false)
}

/// [`validate_change`] for the nodes the admin knows (`known`: each one's
/// id and beacon kind, `service_instances`): each is checked on what it
/// would run, the kind's values alone only while a kind has no node.
pub fn validate_change_on(
    catalog: &Catalog,
    touched: &BTreeSet<String>,
    before: &[Row],
    after: &[Row],
    known: &[(String, String)],
) -> Result<(), String> {
    validate_views(catalog, touched, before, after, false, Some(known))
}

/// [`validate_change`], for a node's own file imported at its first start
/// when `node_file` ([`crate::catalog::Service::check_node_file`]).
pub fn validate_change_as(
    catalog: &Catalog,
    touched: &BTreeSet<String>,
    before: &[Row],
    after: &[Row],
    node_file: bool,
) -> Result<(), String> {
    validate_views(catalog, touched, before, after, node_file, None)
}

fn validate_views(
    catalog: &Catalog,
    touched: &BTreeSet<String>,
    before: &[Row],
    after: &[Row],
    node_file: bool,
    known: Option<&[(String, String)]>,
) -> Result<(), String> {
    let check = |service: &crate::catalog::Service, config| {
        if node_file {
            service.check_node_file(config)
        } else {
            service.check(config)
        }
    };
    for (service, keys) in &catalog.services {
        if !touched.contains(service.kind) {
            continue;
        }
        for node in views(service, before.iter().chain(after.iter()), known) {
            let was = resolve(service, keys, before, node.as_deref());
            let now = resolve(service, keys, after, node.as_deref());
            let Err(problem) = check(service, now.config) else {
                continue;
            };
            if check(service, was.config).err().as_deref() == Some(problem.as_str()) {
                continue;
            }
            let whom = match &node {
                Some(n) => format!("{} on node {n}", service.kind),
                None => service.kind.to_string(),
            };
            return Err(format!("{whom} would refuse this configuration: {problem}"));
        }
    }
    Ok(())
}

/// The admin's own listener and access (§2.8): a change to one of these
/// could cut the admin off, so it is confirmed by typing the value back.
/// Each takes effect at the admin's next restart; only the admin reads
/// them.
pub const ADMIN_LIFELINES: &[&str] = &[
    "api.bind_address",
    "api.auth_enabled",
    "api.auth_token",
    "api.session.signing_key",
    "api.session.previous_signing_keys",
];

/// Whether a change at `address` touches one of the admin's lifelines.
pub fn is_admin_lifeline(catalog: &Catalog, address: &SettingAddress) -> bool {
    if !ADMIN_LIFELINES.contains(&address.key.as_str()) {
        return false;
    }
    match address.layer {
        Layer::Platform => catalog
            .platform_key(&address.key)
            .iter()
            .any(|(s, _)| s.kind == "admin"),
        _ => address.service == "admin",
    }
}

/// A node's kind in the catalog from its beacon's (`call_manager` →
/// `call-manager`).
pub fn kind_of_beacon(beacon_kind: &str) -> String {
    beacon_kind.replace('_', "-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Catalog {
        Catalog::new().expect("the catalog")
    }

    #[test]
    fn every_service_has_store_keys_and_lists_are_whole() {
        let c = catalog();
        for (s, keys) in &c.services {
            assert!(!keys.is_empty(), "{}", s.kind);
            for k in keys {
                assert!(!k.key.contains("[]") && !k.key.contains('*'), "{}", k.key);
            }
        }
        let (_, gw) = c.service("webrtc-gateway").unwrap();
        let turn = gw.iter().find(|k| k.key == "webrtc.turn_servers").unwrap();
        assert!(turn.collection && turn.secret);
        assert_eq!(collection_of("a.b[].c"), Some("a.b"));
        assert_eq!(collection_of("a.*.c"), Some("a"));
        assert_eq!(collection_of("a.b.c"), None);
    }

    #[test]
    fn a_scope_limits_the_layers() {
        let c = catalog();
        // A node key per kind and per node.
        let node = SettingAddress::node("admin", "admin-1", "api.bind_address");
        assert!(c.resolve_address(&node).is_ok());
        assert!(c
            .resolve_address(&SettingAddress::service("admin", "api.bind_address"))
            .is_ok());
        assert!(c
            .resolve_address(&SettingAddress::platform("api.bind_address"))
            .is_err());
        // A platform key at the platform only, for every service that has it.
        let token = SettingAddress::platform("events.auth_token");
        let applies: Vec<&str> = c
            .resolve_address(&token)
            .unwrap()
            .iter()
            .map(|(s, _)| s.kind)
            .collect();
        assert!(applies.contains(&"call-manager") && applies.contains(&"admin"));
        let err = c
            .resolve_address(&SettingAddress::service(
                "call-manager",
                "events.auth_token",
            ))
            .unwrap_err();
        assert!(err.contains("platform setting"), "{err}");
        // Bootstrap, never read, unknown, an entry of a list.
        let err = c
            .resolve_address(&SettingAddress::service("sbc", "redis_url"))
            .unwrap_err();
        assert!(err.contains("bootstrap"), "{err}");
        let err = c
            .resolve_address(&SettingAddress::service(
                "registrar",
                "registrar.max_expires",
            ))
            .unwrap_err();
        assert!(err.contains("never read"), "{err}");
        let err = c
            .resolve_address(&SettingAddress::service("registrar", "nope.nothing"))
            .unwrap_err();
        assert!(err.contains("not a setting"), "{err}");
        let err = c
            .resolve_address(&SettingAddress::service(
                "webrtc-gateway",
                "webrtc.turn_servers[].uri",
            ))
            .unwrap_err();
        assert!(err.contains("whole list"), "{err}");
        assert!(c
            .resolve_address(&SettingAddress::service("nobody", "a"))
            .is_err());
    }

    #[test]
    fn values_are_checked_against_the_schema() {
        let c = catalog();
        let (admin, keys) = c.service("admin").unwrap();
        let bind = keys.iter().find(|k| k.key == "api.bind_address").unwrap();
        assert!(check_value(admin, bind, &json!("0.0.0.0:8080")).is_ok());
        let err = check_value(admin, bind, &json!(8080)).unwrap_err();
        assert!(err.contains("api.bind_address"), "{err}");
        let ttl = keys
            .iter()
            .find(|k| k.key == "api.session.access_ttl_secs")
            .unwrap();
        assert!(check_value(admin, ttl, &json!(600)).is_ok());
        assert!(check_value(admin, ttl, &json!(-1)).is_err());
        assert!(check_value(admin, ttl, &json!("600")).is_err());
        // A secret's value is not repeated.
        let token = keys.iter().find(|k| k.key == "api.auth_token").unwrap();
        let err = check_value(admin, token, &json!(["s3cret-value"])).unwrap_err();
        assert!(!err.contains("s3cret-value"), "{err}");
    }

    #[test]
    fn layers_resolve_from_the_platform_to_the_node() {
        let c = catalog();
        let (cm, keys) = c.service("call-manager").unwrap();
        let rows = vec![
            Row {
                address: SettingAddress::platform("events.server_url"),
                value: json!("http://events:8090"),
            },
            Row {
                address: SettingAddress::service("call-manager", "http.bind_address"),
                value: json!("0.0.0.0:8081"),
            },
            Row {
                address: SettingAddress::node("call-manager", "cm-2", "http.bind_address"),
                value: json!("10.0.0.2:8081"),
            },
            Row {
                address: SettingAddress::node("call-manager", "cm-3", "http.bind_address"),
                value: json!("10.0.0.3:8081"),
            },
        ];
        let kind = resolve(cm, keys, &rows, None);
        assert_eq!(kind.config["events"]["server_url"], "http://events:8090");
        assert_eq!(kind.config["http"]["bind_address"], "0.0.0.0:8081");
        assert_eq!(kind.sources["http.bind_address"].layer, Layer::Service);
        let node = resolve(cm, keys, &rows, Some("cm-2"));
        assert_eq!(node.config["http"]["bind_address"], "10.0.0.2:8081");
        assert_eq!(node.sources["http.bind_address"].target, "cm-2");
        assert_eq!(node.sources["events.server_url"].layer, Layer::Platform);
        // Rows for another kind are not this one's.
        let (sbc, sbc_keys) = c.service("sbc").unwrap();
        assert!(resolve(sbc, sbc_keys, &rows, None).sources.is_empty());
    }

    #[test]
    fn a_change_the_service_would_refuse_is_refused() {
        let c = catalog();
        let touched: BTreeSet<String> = ["admin".to_string()].into();
        // A non-loopback listener with the API's authentication off.
        let after = vec![
            Row {
                address: SettingAddress::service("admin", "api.bind_address"),
                value: json!("0.0.0.0:8080"),
            },
            Row {
                address: SettingAddress::service("admin", "api.auth_enabled"),
                value: json!(false),
            },
        ];
        let err = validate_change(&c, &touched, &[], &after).unwrap_err();
        assert!(err.starts_with("admin would refuse"), "{err}");
        // Per node too.
        let after = vec![
            Row {
                address: SettingAddress::service("admin", "api.auth_enabled"),
                value: json!(false),
            },
            Row {
                address: SettingAddress::node("admin", "admin-2", "api.bind_address"),
                value: json!("0.0.0.0:8080"),
            },
        ];
        let err = validate_change(&c, &touched, &[], &after).unwrap_err();
        assert!(err.contains("on node admin-2"), "{err}");
        // A refusal the store already had is not the change's.
        let err_before = vec![Row {
            address: SettingAddress::service("backup", "backup.poll_secs"),
            value: json!(30),
        }];
        let touched: BTreeSet<String> = ["backup".to_string()].into();
        assert!(validate_change(&c, &touched, &[], &err_before).is_ok());
        let zero = vec![Row {
            address: SettingAddress::service("backup", "backup.poll_secs"),
            value: json!(0),
        }];
        // The backup service already refuses for want of its database URL
        // (bootstrap): that refusal is the same before and after.
        assert!(validate_change(&c, &touched, &[], &zero).is_ok());
    }

    /// A kind's change is checked on what each node the admin knows would
    /// run, not on the kind's values alone where every node has its own
    /// (`docs/LIVE_SETTINGS.md` L6).
    #[test]
    fn a_kinds_change_is_checked_on_its_nodes() {
        let c = catalog();
        let known = |nodes: &[(&str, &str)]| -> Vec<(String, String)> {
            nodes
                .iter()
                .map(|(id, kind)| (id.to_string(), kind.to_string()))
                .collect()
        };
        // The registrar's authentication off for the kind, where its one
        // node listens on loopback alone: taken. Its default listener,
        // which no node runs, is not asked about.
        let loopback: Vec<Row> = ["sip.udp_bind", "sip.tcp_bind", "sip.sips_bind"]
            .iter()
            .map(|k| Row {
                address: SettingAddress::node("registrar", "reg-1", k),
                value: json!("127.0.0.1:5060"),
            })
            .collect();
        let mut off = loopback.clone();
        off.push(Row {
            address: SettingAddress::service("registrar", "registrar.auth_enabled"),
            value: json!(false),
        });
        let touched: BTreeSet<String> = ["registrar".to_string()].into();
        let one = known(&[("reg-1", "registrar")]);
        validate_change_on(&c, &touched, &loopback, &off, &one).unwrap();
        // The old check refused it for the default listener.
        assert!(validate_change(&c, &touched, &loopback, &off).is_err());
        // A second node known on the defaults would run it: refused, by name.
        let two = known(&[("reg-1", "registrar"), ("reg-2", "registrar")]);
        let err = validate_change_on(&c, &touched, &loopback, &off, &two).unwrap_err();
        assert!(
            err.starts_with("registrar on node reg-2 would refuse"),
            "{err}"
        );
        // No node known or with values: the kind's values are what is checked.
        let bare = vec![Row {
            address: SettingAddress::service("registrar", "registrar.auth_enabled"),
            value: json!(false),
        }];
        let err = validate_change_on(&c, &touched, &[], &bare, &[]).unwrap_err();
        assert!(err.starts_with("registrar would refuse"), "{err}");

        // Sites' links on for the admin, whose node has its certificate:
        // taken; without one on that node, refused.
        let cert: Vec<Row> = [
            ("link.cert", "/certs/link.pem"),
            ("link.key", "/certs/link.key"),
        ]
        .iter()
        .map(|(k, v)| Row {
            address: SettingAddress::node("admin", "admin-1", k),
            value: json!(v),
        })
        .collect();
        let mut on = cert.clone();
        on.push(Row {
            address: SettingAddress::service("admin", "link.enabled"),
            value: json!(true),
        });
        let touched: BTreeSet<String> = ["admin".to_string()].into();
        let admin = known(&[("admin-1", "admin")]);
        validate_change_on(&c, &touched, &cert, &on, &admin).unwrap();
        let both = known(&[("admin-1", "admin"), ("admin-2", "admin")]);
        let err = validate_change_on(&c, &touched, &cert, &on, &both).unwrap_err();
        assert!(
            err.contains("on node admin-2") && err.contains("link.cert"),
            "{err}"
        );
        // A beacon's kind is spelt with underscores.
        let cm = known(&[("cm-1", "call_manager")]);
        let (cm_service, _) = c.service("call-manager").unwrap();
        assert_eq!(
            views(cm_service, std::iter::empty(), Some(&cm)),
            vec![Some("cm-1".to_string())]
        );
    }

    #[test]
    fn the_admins_lifelines_are_its_own() {
        let c = catalog();
        assert!(is_admin_lifeline(
            &c,
            &SettingAddress::node("admin", "a1", "api.bind_address")
        ));
        assert!(is_admin_lifeline(
            &c,
            &SettingAddress::platform("api.auth_token")
        ));
        assert!(!is_admin_lifeline(
            &c,
            &SettingAddress::service("call-manager", "http.bind_address")
        ));
        for key in ADMIN_LIFELINES {
            let (_, keys) = c.service("admin").unwrap();
            assert!(
                keys.iter().any(|k| k.key == *key),
                "{key} is not an admin setting"
            );
        }
        assert_eq!(kind_of_beacon("call_manager"), "call-manager");
    }

    #[test]
    fn keys_the_store_does_not_take_are_listed_with_why() {
        let c = catalog();
        let (service, keys) = c.service("call-manager").unwrap();
        let other = not_stored(service, keys);
        let find = |k: &str| other.iter().find(|n| n.key == k);
        assert_eq!(find("events.webhooks").map(|n| n.mode), Some("content"));
        assert_eq!(
            find("events.redis_channel").map(|n| n.mode),
            Some("never_read")
        );
        assert!(other.iter().any(|n| n.mode == "bootstrap"));
        assert!(other.iter().all(|n| !keys.iter().any(|k| k.key == n.key)));
        assert!(other.iter().all(|n| !n.key.contains("[]")));
        let names: BTreeSet<&str> = other.iter().map(|n| n.key.as_str()).collect();
        assert_eq!(names.len(), other.len(), "each named once");
    }
}
