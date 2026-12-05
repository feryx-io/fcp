//! The catalog: every setting of every service, read from the marks
//! `#[section]` leaves in each configuration struct's JSON Schema
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.1).

use schemars::{JsonSchema, Schema};
use serde::Serialize;
use serde_json::{Map, Value};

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
    /// Taken without a restart.
    Live,
    /// Taken at the next start, and why.
    Restart(String),
    /// Needed before the database is reached: never stored.
    Bootstrap,
    /// Never read, and why: accepted with a warning for one release, then
    /// refused (Q11).
    Unused(String),
    /// A platform's or tenant's records, which move to a table of their
    /// own rather than settings (§2.9), and where.
    Content(String),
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
}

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
}

impl Service {
    pub fn of<T: JsonSchema>(kind: &'static str, binary: &'static str, reads_store: bool) -> Self {
        Self {
            kind,
            binary,
            reads_store,
            schema: || schemars::schema_for!(T),
        }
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
            problems: Vec::new(),
        };
        walk.section("", root, 0);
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

    fn section(&mut self, prefix: &str, schema: &Value, depth: usize) {
        if depth > 12 {
            self.problems.push(format!("{prefix}: nested too deep"));
            return;
        }
        let schema = self.value_schema(schema).clone();
        let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
            // An array of tables or a table of tables.
            if let Some(items) = schema.get("items") {
                return self.section(&format!("{prefix}[]"), items, depth + 1);
            }
            if let Some(entry) = schema.get("additionalProperties").filter(|v| v.is_object()) {
                return self.section(&format!("{prefix}.*"), entry, depth + 1);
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
                self.section(&key, field, depth + 1);
                continue;
            }
            match self.setting(&key, field) {
                Ok(s) => self.settings.push(s),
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
                Some("live") => Apply::Live,
                Some("bootstrap") => Apply::Bootstrap,
                Some("restart") => Apply::Restart(
                    text(field, "x-fcp-restart")
                        .ok_or_else(|| format!("{key}: restart without a reason"))?,
                ),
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
