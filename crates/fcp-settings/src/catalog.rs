//! The catalog: every setting of every service, read from the marks
//! `#[section]` leaves in each configuration struct's JSON Schema
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.1).

use schemars::{JsonSchema, Schema};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};
use std::sync::Arc;

/// Who a setting is one value for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// One value for the whole deployment.
    Platform,
    /// One value for every node of a kind.
    Service,
    /// True of one machine and not another; may be set for the kind as a
    /// default and per node.
    Node,
}

/// How a setting reaches a running node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "reason")]
pub enum Apply {
    /// Taken without a restart (`docs/LIVE_SETTINGS.md` §2).
    Live(Takes),
    /// Taken at the next start, and why.
    Restart(Restart),
    /// Needed before the database is reached: never stored.
    Bootstrap,
    /// Never read, and why: accepted with a warning for one release, then
    /// refused (Q11).
    Unused(String),
    /// A platform's or tenant's records, which move to a table of their
    /// own rather than settings (§2.9), and where.
    Content(String),
}

impl Apply {
    /// Live, at once.
    pub const LIVE: Apply = Apply::Live(Takes::AtOnce);

    pub fn is_live(&self) -> bool {
        matches!(self, Apply::Live(_))
    }

    pub fn is_restart(&self) -> bool {
        matches!(self, Apply::Restart(_))
    }
}

/// When a live setting's change is applied (`docs/LIVE_SETTINGS.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Takes {
    /// Read at each use: what is running sees the new value.
    AtOnce,
    /// To what starts after the change; what is running keeps the value it
    /// started with: calls, connections, requests, rooms, records or
    /// passes.
    ForNew(&'static str),
}

impl Takes {
    fn parse(new: Option<String>) -> Result<Self, String> {
        match new.as_deref() {
            None => Ok(Takes::AtOnce),
            Some(n) => NEW
                .iter()
                .find(|x| **x == n)
                .map(|x| Takes::ForNew(x))
                .ok_or_else(|| format!("live for new {n}: not one of {}", NEW.join(", "))),
        }
    }
}

/// What a live setting may be applied to when not at once.
pub const NEW: [&str; 6] = [
    "calls",
    "connections",
    "requests",
    "rooms",
    "records",
    "passes",
];

/// Why a setting takes a restart: a closed list (`docs/LIVE_SETTINGS.md`
/// §3.1), held by the macro and the catalog test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Because {
    /// A SIP address or listener that phones, peers or dialogs hold.
    Socket,
    /// A database pool's size or wait.
    Pool,
    /// Files are under the old path.
    Directory,
    /// A device or thread pool opened once.
    Device,
    /// One of the admin's own lifelines (§2.8 of the configuration design).
    Lifeline,
    /// How calls are counted across the cluster.
    Counting,
    /// Where state lives.
    Store,
    /// Not live yet: phases L1–L5 make it live.
    NotYetLive,
}

impl Because {
    pub const ALL: [Because; 8] = [
        Because::Socket,
        Because::Pool,
        Because::Directory,
        Because::Device,
        Because::Lifeline,
        Because::Counting,
        Because::Store,
        Because::NotYetLive,
    ];

    /// As the macro and the API write it: `socket`, `not_yet_live`.
    pub fn name(self) -> &'static str {
        match self {
            Because::Socket => "socket",
            Because::Pool => "pool",
            Because::Directory => "directory",
            Because::Device => "device",
            Because::Lifeline => "lifeline",
            Because::Counting => "counting",
            Because::Store => "store",
            Because::NotYetLive => "not_yet_live",
        }
    }

    /// As `docs/SETTINGS.md` and the page show it.
    pub fn words(self) -> &'static str {
        match self {
            Because::NotYetLive => "not yet live",
            other => other.name(),
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.name() == name)
    }
}

/// A restart-only setting's reason: one of the closed list, and the words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Restart {
    pub because: Because,
    pub reason: String,
}

/// One setting, as the page and `docs/SETTINGS.md` show it.
#[derive(Debug, Clone, Serialize)]
pub struct Setting {
    /// The key within its service, as the file writes it: `sip.udp_bind`.
    /// `[]` stands for any entry of an array of tables, and `*` for any
    /// name of a table of tables.
    pub key: String,
    pub description: String,
    pub scope: Option<Scope>,
    pub apply: Apply,
    pub secret: bool,
    pub format: Option<String>,
    /// The default, unless the setting is secret.
    pub default: Option<Value>,
    /// The value's shape: `integer`, `string or none`, `list of string`,
    /// `one of a, b`.
    pub kind: String,
    /// The field's JSON Schema, as the service's schema has it (`$ref`s
    /// into its `$defs`): what a stored value is checked against.
    #[serde(skip)]
    pub schema: Value,
}

/// A list or table of tables (`[[x]]`, `[x.*]`): the key that holds it, and
/// its schema. Its entries' settings are stored as the whole list or table
/// under this key (`crate::store`).
#[derive(Debug, Clone)]
pub struct Collection {
    pub key: String,
    pub schema: Value,
}

/// Deserialize a whole configuration and run the service's own checks.
type Check = Arc<dyn Fn(Value) -> Result<(), String> + Send + Sync>;

/// The whole configuration as the code's defaults make it, when an empty
/// file deserializes.
type Defaults = fn() -> Option<Value>;

/// A service whose configuration is in the catalog.
pub struct Service {
    /// The kind, as the store and the page name it: `registrar`.
    pub kind: &'static str,
    /// The binary that reads it: `fcp-registrar`.
    pub binary: &'static str,
    /// Whether the binary takes its settings from the store (C5–C8). Until
    /// it does, it reads its file at startup and every change to it takes
    /// a restart, whatever a setting's own mark says.
    pub reads_store: bool,
    schema: fn() -> Schema,
    check: Check,
    /// The check for a node's own file imported at its first start, when
    /// it differs from `check` (C5): a rule a node meets with its pins,
    /// which the store never sees, left to the node.
    node_file_check: Option<Check>,
    defaults: Defaults,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service")
            .field("kind", &self.kind)
            .field("binary", &self.binary)
            .field("reads_store", &self.reads_store)
            .finish()
    }
}

impl Service {
    /// A service whose configuration is `T`, checked by deserializing it.
    pub fn of<T: JsonSchema + DeserializeOwned + Serialize + 'static>(
        kind: &'static str,
        binary: &'static str,
        reads_store: bool,
    ) -> Self {
        Self {
            kind,
            binary,
            reads_store,
            schema: || schemars::schema_for!(T),
            defaults: || {
                serde_json::from_value::<T>(Value::Object(Map::new()))
                    .ok()
                    .and_then(|t| serde_json::to_value(t).ok())
            },
            check: Arc::new(|v| {
                serde_json::from_value::<T>(v)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }),
            node_file_check: None,
        }
    }

    /// The same, with the checks the service runs at startup
    /// (`validate_config`) run on the deserialized configuration too.
    pub fn checked<T: JsonSchema + DeserializeOwned + Serialize + 'static>(
        kind: &'static str,
        binary: &'static str,
        reads_store: bool,
        validate: fn(&T) -> anyhow::Result<()>,
    ) -> Self {
        Self {
            check: Arc::new(move |v| {
                let config = serde_json::from_value::<T>(v).map_err(|e| e.to_string())?;
                validate(&config).map_err(|e| format!("{e:#}"))
            }),
            ..Self::of::<T>(kind, binary, reads_store)
        }
    }

    /// The check a node's own file is held to when the node imports it
    /// (`validate` on the deserialized configuration) instead of the
    /// startup checks: for a rule the node meets with pins the store
    /// never sees, which the node itself checks at every start.
    pub fn with_node_file_check<T: DeserializeOwned + 'static>(
        mut self,
        validate: fn(&T) -> anyhow::Result<()>,
    ) -> Self {
        self.node_file_check = Some(Arc::new(move |v| {
            let config = serde_json::from_value::<T>(v).map_err(|e| e.to_string())?;
            validate(&config).map_err(|e| format!("{e:#}"))
        }));
        self
    }

    /// Deserialize a whole configuration, as JSON, into the service's
    /// struct and run its checks; the service's own message when it
    /// refuses.
    pub fn check(&self, config: Value) -> Result<(), String> {
        (self.check)(config)
    }

    /// [`Service::check`] for a node's own file imported at its first
    /// start ([`Service::with_node_file_check`]).
    pub fn check_node_file(&self, config: Value) -> Result<(), String> {
        match &self.node_file_check {
            Some(check) => check(config),
            None => (self.check)(config),
        }
    }

    /// The whole configuration as the code's defaults make it: an empty
    /// file deserialized and written back. `None` for a service an empty
    /// file does not satisfy. A secret is never written back, so it is
    /// absent.
    pub fn defaults(&self) -> Option<Value> {
        (self.defaults)()
    }

    /// The JSON Schema's `$defs`, which a setting's schema refers into.
    pub fn defs(&self) -> Map<String, Value> {
        self.schema()
            .as_value()
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    /// The lists and tables of tables, by the key that holds each.
    pub fn collections(&self) -> Vec<Collection> {
        let schema = self.schema();
        let root = schema.as_value();
        let mut walk = Walk {
            defs: self.defs(),
            settings: Vec::new(),
            collections: Vec::new(),
            problems: Vec::new(),
        };
        walk.section("", root, 0, None);
        walk.collections
    }

    /// The JSON Schema of the service's whole file, marks and all.
    pub fn schema(&self) -> Schema {
        (self.schema)()
    }

    /// Every setting, in the file's order.
    pub fn settings(&self) -> Result<Vec<Setting>, Vec<String>> {
        let schema = self.schema();
        let root = schema.as_value();
        let defs = root
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut walk = Walk {
            defs,
            settings: Vec::new(),
            collections: Vec::new(),
            problems: Vec::new(),
        };
        walk.section("", root, 0, None);
        if walk.problems.is_empty() {
            Ok(walk.settings)
        } else {
            Err(walk.problems)
        }
    }
}

struct Walk {
    defs: Map<String, Value>,
    settings: Vec<Setting>,
    collections: Vec<Collection>,
    problems: Vec<String>,
}

impl Walk {
    /// The schema a `$ref` names, or the schema itself.
    fn deref<'a>(&'a self, schema: &'a Value) -> &'a Value {
        match schema.get("$ref").and_then(Value::as_str) {
            Some(r) => r
                .strip_prefix("#/$defs/")
                .and_then(|name| self.defs.get(name))
                .unwrap_or(schema),
            None => schema,
        }
    }

    /// The schema of the value when there is one: an `Option`'s `null`
    /// branch dropped, and a `$ref` followed.
    fn value_schema<'a>(&'a self, schema: &'a Value) -> &'a Value {
        for union in ["anyOf", "oneOf"] {
            if let Some(branches) = schema.get(union).and_then(Value::as_array) {
                let real: Vec<&Value> = branches.iter().filter(|b| !is_null(b)).collect();
                if real.len() == 1 && branches.len() == 2 {
                    return self.deref(real[0]);
                }
            }
        }
        self.deref(schema)
    }

    /// `held`: the section is held to a restart in this binary (a shared
    /// section whose live keys it does not apply yet).
    fn section(&mut self, prefix: &str, schema: &Value, depth: usize, held: Option<Restart>) {
        if depth > 12 {
            self.problems.push(format!("{prefix}: nested too deep"));
            return;
        }
        let schema = self.value_schema(schema).clone();
        let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
            // An array of tables or a table of tables.
            if schema.get("items").is_some()
                || schema
                    .get("additionalProperties")
                    .is_some_and(Value::is_object)
            {
                self.collections.push(Collection {
                    key: prefix.to_string(),
                    schema: schema.clone(),
                });
            }
            if let Some(items) = schema.get("items") {
                return self.section(&format!("{prefix}[]"), items, depth + 1, held);
            }
            if let Some(entry) = schema.get("additionalProperties").filter(|v| v.is_object()) {
                return self.section(&format!("{prefix}.*"), entry, depth + 1, held);
            }
            self.problems.push(format!(
                "{prefix}: marked as a section, but it is not a table"
            ));
            return;
        };
        for (name, field) in properties {
            let key = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}.{name}")
            };
            if field.get("x-fcp-section") == Some(&Value::Bool(true)) {
                if text(field, "description").is_none() {
                    self.problems
                        .push(format!("{key}: a section needs a description"));
                }
                let inner = match (
                    text(field, "x-fcp-held-restart"),
                    text(field, "x-fcp-held-because")
                        .as_deref()
                        .and_then(Because::parse),
                ) {
                    (Some(reason), Some(because)) => Some(Restart { because, reason }),
                    _ => held.clone(),
                };
                self.section(&key, field, depth + 1, inner);
                continue;
            }
            match self.setting(&key, field) {
                Ok(mut s) => {
                    if let (Some(held), true) = (&held, s.apply.is_live()) {
                        s.apply = Apply::Restart(held.clone());
                    }
                    self.settings.push(s)
                }
                Err(p) => self.problems.push(p),
            }
        }
    }

    fn setting(&self, key: &str, field: &Value) -> Result<Setting, String> {
        let description = text(field, "description")
            .ok_or_else(|| format!("{key}: no description (a /// on the field)"))?;
        let scope = match text(field, "x-fcp-scope").as_deref() {
            Some("platform") => Some(Scope::Platform),
            Some("service") => Some(Scope::Service),
            Some("node") => Some(Scope::Node),
            None => None,
            Some(other) => return Err(format!("{key}: unknown scope {other}")),
        };
        let apply = if let Some(why) = text(field, "x-fcp-unused") {
            Apply::Unused(why)
        } else if let Some(to) = text(field, "x-fcp-content") {
            Apply::Content(to)
        } else {
            match text(field, "x-fcp-apply").as_deref() {
                Some("live") => Apply::Live(
                    Takes::parse(text(field, "x-fcp-for-new"))
                        .map_err(|e| format!("{key}: {e}"))?,
                ),
                Some("bootstrap") => Apply::Bootstrap,
                Some("restart") => Apply::Restart(Restart {
                    reason: text(field, "x-fcp-restart")
                        .ok_or_else(|| format!("{key}: restart without a reason"))?,
                    because: text(field, "x-fcp-because")
                        .as_deref()
                        .and_then(Because::parse)
                        .ok_or_else(|| {
                            format!("{key}: restart without one of the closed list of reasons")
                        })?,
                }),
                _ => {
                    return Err(format!(
                        "{key}: not marked (its struct needs #[fcp_settings_macros::section] \
                         and the field a #[setting(...)])"
                    ))
                }
            }
        };
        let secret = field.get("x-fcp-secret") == Some(&Value::Bool(true));
        let default = if secret {
            None
        } else if let Some(shown) = text(field, "x-fcp-default") {
            Some(Value::String(shown))
        } else {
            field.get("default").cloned()
        };
        Ok(Setting {
            key: key.to_string(),
            description,
            scope,
            apply,
            secret,
            format: text(field, "x-fcp-format"),
            default,
            kind: self.kind(field),
            schema: field.clone(),
        })
    }

    /// The value's shape in a few words.
    fn kind(&self, field: &Value) -> String {
        if field.get("x-fcp-content").is_some() {
            return "records".into();
        }
        let mut optional = false;
        let mut schema = field;
        for union in ["anyOf", "oneOf"] {
            if let Some(branches) = field.get(union).and_then(Value::as_array) {
                optional |= branches.iter().any(is_null);
                let real: Vec<&Value> = branches.iter().filter(|b| !is_null(b)).collect();
                if real.len() == 1 {
                    schema = real[0];
                } else if !real.is_empty() {
                    let names: Vec<String> = real
                        .iter()
                        .flat_map(|b| self.enum_values(self.deref(b)))
                        .collect();
                    let base = if names.is_empty() {
                        "one of several shapes".to_string()
                    } else {
                        format!("one of {}", names.join(", "))
                    };
                    return if optional {
                        format!("{base}, or none")
                    } else {
                        base
                    };
                }
            }
        }
        let schema = self.deref(schema);
        let mut base = self.shape(schema);
        if let Some(types) = schema.get("type").and_then(Value::as_array) {
            optional |= types.iter().any(|t| t == "null");
        }
        if optional {
            base.push_str(" or none");
        }
        base
    }

    fn enum_values(&self, schema: &Value) -> Vec<String> {
        if let Some(values) = schema.get("enum").and_then(Value::as_array) {
            return values
                .iter()
                .filter(|v| !v.is_null())
                .map(|v| {
                    v.as_str()
                        .map(String::from)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect();
        }
        if let Some(c) = schema.get("const") {
            return vec![c
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| c.to_string())];
        }
        for union in ["oneOf", "anyOf"] {
            if let Some(branches) = schema.get(union).and_then(Value::as_array) {
                return branches
                    .iter()
                    .flat_map(|b| self.enum_values(self.deref(b)))
                    .collect();
            }
        }
        Vec::new()
    }

    fn shape(&self, schema: &Value) -> String {
        let values = self.enum_values(schema);
        if !values.is_empty() {
            return format!("one of {}", values.join(", "));
        }
        let ty = match schema.get("type") {
            Some(Value::String(t)) => t.clone(),
            Some(Value::Array(ts)) => ts
                .iter()
                .filter_map(Value::as_str)
                .filter(|t| *t != "null")
                .collect::<Vec<_>>()
                .join(" or "),
            _ => String::new(),
        };
        match ty.as_str() {
            "array" => match schema.get("items") {
                Some(items) => format!("list of {}", self.shape(self.deref(items))),
                None => "list".into(),
            },
            "object" => "table".into(),
            "" => "any".into(),
            other => other.into(),
        }
    }
}

fn is_null(schema: &Value) -> bool {
    schema.get("type") == Some(&Value::String("null".into()))
}

fn text(schema: &Value, key: &str) -> Option<String> {
    schema
        .get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The keys a file sets that are never read: each one a warning for this
/// release, refused in the next (Q11).
pub fn unused_keys_set(service: &Service, file: &Value) -> Vec<(String, String)> {
    let Ok(settings) = service.settings() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for s in settings {
        if let Apply::Unused(why) = &s.apply {
            let parts: Vec<&str> = s.key.split('.').collect();
            if is_set(file, &parts) {
                found.push((s.key.clone(), why.clone()));
            }
        }
    }
    found
}

fn is_set(value: &Value, path: &[&str]) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return true;
    };
    let (name, each) = match first.strip_suffix("[]") {
        Some(name) => (name, true),
        None => (*first, false),
    };
    let next: Vec<&Value> = if name == "*" {
        value
            .as_object()
            .map(|o| o.values().collect())
            .unwrap_or_default()
    } else {
        value.get(name).into_iter().collect()
    };
    next.into_iter().any(|v| {
        if each {
            v.as_array()
                .is_some_and(|items| items.iter().any(|i| is_set(i, rest)))
        } else {
            is_set(v, rest)
        }
    })
}
