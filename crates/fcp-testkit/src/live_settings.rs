//! Every live setting of a service changed through the admin, and the node
//! seen to take it (`docs/LIVE_SETTINGS.md` §4, L0b).
//!
//! [`change_every_live_key`] reads the service's live keys from the admin's
//! schema, makes a changed value for each from its schema and the node's
//! value (the next integer, a flipped switch, another of an enum's values,
//! a string with a suffix), drops what the admin refuses, saves the rest as
//! one change, and waits for the node to report it applied with nothing
//! pending, no error, and still healthy.
//!
//! It catches a live key whose change the node refuses, fails on, or holds
//! back as pending. A key the node reads at startup and then ignores looks
//! the same as one it applies: the tests of each phase prove the effect.

use serde_json::{json, Map, Value};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// Whether the node still serves, asked after the change.
pub type Healthy = Box<dyn Fn() -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

/// What the sweep did.
///
/// A secret gets a new random value: what the test reaches the node with
/// goes in [`Sweep::keep`].
#[derive(Debug, Default)]
pub struct LiveSweep {
    /// Keys changed and taken.
    pub changed: Vec<String>,
    /// Keys whose made-up value the admin refused, and why: a value the
    /// sweep cannot make, not a fault of the node.
    pub refused: Vec<(String, String)>,
    /// Keys left alone, and why (a lifeline, a list, a pin, an address or
    /// path, unset with no shape to give it, or kept by the test).
    pub skipped: Vec<(String, &'static str)>,
}

/// The admin and the node the sweep works through.
pub struct Sweep<'a> {
    /// The admin's HTTP port on the loopback.
    pub admin: u16,
    pub admin_token: &'a str,
    /// The service's kind, as the store names it: `registrar`.
    pub kind: &'a str,
    /// The node's id.
    pub node: &'a str,
    /// Keys the test itself relies on (the token it reaches the node with),
    /// left alone.
    pub keep: &'a [&'a str],
    pub healthy: Healthy,
}

async fn request(s: &Sweep<'_>, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let auth = format!("Bearer {}", s.admin_token);
    let body = body.map(|b| b.to_string());
    let (code, text) = crate::smoke::http_request(
        method,
        &crate::smoke::loopback(s.admin, path),
        &[
            ("Authorization", &auth),
            ("Content-Type", "application/json"),
        ],
        body.as_deref(),
    )
    .await
    .unwrap_or_else(|e| panic!("{method} {path}: {e}"));
    (
        code,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn get(s: &Sweep<'_>, path: &str) -> Value {
    request(s, "GET", path, None).await.1
}

async fn send(s: &Sweep<'_>, method: &str, path: &str, body: Value) -> (u16, Value) {
    request(s, method, path, Some(body)).await
}

/// `$ref`s into the service's `defs` followed, and an optional value's
/// `null` branch dropped: the shape a value takes.
fn shape(schema: &Value, defs: &Value) -> Value {
    let mut s = schema.clone();
    for _ in 0..8 {
        if let Some(r) = s.get("$ref").and_then(Value::as_str) {
            let name = r.rsplit('/').next().unwrap_or(r);
            s = defs.get(name).cloned().unwrap_or(Value::Bool(true));
            continue;
        }
        let branches = s
            .get("anyOf")
            .or_else(|| s.get("oneOf"))
            .and_then(Value::as_array)
            .cloned();
        if let Some(b) = branches {
            let not_null: Vec<_> = b
                .into_iter()
                .filter(|x| x.get("type").and_then(Value::as_str) != Some("null"))
                .collect();
            if not_null.len() == 1 {
                s = not_null[0].clone();
                continue;
            }
            // An enum written as one constant per branch.
            let consts: Vec<Value> = not_null
                .iter()
                .filter_map(|x| {
                    x.get("const")
                        .cloned()
                        .or_else(|| x.get("enum").and_then(|e| e.get(0)).cloned())
                })
                .collect();
            if consts.len() == not_null.len() && !consts.is_empty() {
                return json!({ "enum": consts });
            }
            return Value::Bool(true);
        }
        if let Some(types) = s.get("type").and_then(Value::as_array) {
            let not_null: Vec<_> = types
                .iter()
                .filter(|t| t.as_str() != Some("null"))
                .collect();
            if not_null.len() == 1 {
                let mut m = s.as_object().cloned().unwrap_or_default();
                m.insert("type".into(), not_null[0].clone());
                s = Value::Object(m);
            }
        }
        break;
    }
    s
}

/// A value other than `now` the shape allows, or why there is none.
fn changed(schema: &Value, format: Option<&str>, now: &Value) -> Result<Value, &'static str> {
    if let Some(options) = schema.get("enum").and_then(Value::as_array) {
        return options
            .iter()
            .find(|o| *o != now)
            .cloned()
            .ok_or("an enum of one");
    }
    let min = schema.get("minimum").and_then(Value::as_f64);
    let max = schema.get("maximum").and_then(Value::as_f64);
    match schema.get("type").and_then(Value::as_str) {
        Some("boolean") => Ok(Value::Bool(!now.as_bool().unwrap_or(false))),
        Some("integer") => {
            let n = match now.as_i64() {
                Some(n) => n,
                None => return Ok(json!(min.map(|m| m as i64).unwrap_or(0).max(30))),
            };
            let up = n + 1;
            if max.is_none_or(|m| (up as f64) <= m) {
                Ok(json!(up))
            } else if min.is_none_or(|m| ((n - 1) as f64) >= m) {
                Ok(json!(n - 1))
            } else {
                Err("an integer with one value")
            }
        }
        Some("number") => {
            let n = now.as_f64().unwrap_or(1.0);
            let up = n * 1.5 + 0.5;
            if max.is_none_or(|m| up <= m) {
                Ok(json!(up))
            } else {
                Ok(json!(min.map(|m| (m + n) / 2.0).unwrap_or(n / 2.0)))
            }
        }
        Some("string") => {
            if format.is_some() {
                return Err("an address, URL or path");
            }
            match now.as_str() {
                // An id: another of the same shape (`tenant-<uuid>`).
                Some(s) if uuid_at(s).is_some() => {
                    let at = uuid_at(s).unwrap_or(0);
                    Ok(json!(format!("{}{}", &s[..at], uuid::Uuid::new_v4())))
                }
                Some(s) if !s.is_empty() => Ok(json!(format!("{s}-live"))),
                _ => Err("an unset string"),
            }
        }
        Some("array") | Some("object") => Err("a list or table"),
        _ => Err("a value with no single shape"),
    }
}

/// Where a UUID that ends `s` starts, if one does.
fn uuid_at(s: &str) -> Option<usize> {
    let at = s.len().checked_sub(36)?;
    uuid::Uuid::parse_str(s.get(at..)?).ok().map(|_| at)
}

/// The change for `key`, at the layer its scope is set at.
fn change_for(kind: &str, node: &str, k: &Value, value: Value) -> Value {
    let key = k["key"].as_str().unwrap_or_default();
    match k["scope"].as_str() {
        Some("platform") => json!({
            "layer": "platform",
            "key": k["stored_as"].as_str().unwrap_or(key),
            "value": value,
        }),
        Some("node") => json!({
            "layer": "node", "target": node, "service": kind, "key": key, "value": value,
        }),
        _ => json!({ "layer": "service", "service": kind, "key": key, "value": value }),
    }
}

/// Change every live key of `s.kind` the sweep can make a value for, and
/// see `s.node` take them all. Panics, naming the keys, if the node reports
/// an error, a restart pending, never catches up, or stops serving.
pub async fn change_every_live_key(s: &Sweep<'_>) -> LiveSweep {
    let schema = get(
        s,
        &format!("/api/v1/system/settings/schema?service={}", s.kind),
    )
    .await;
    let service = schema["services"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["kind"] == s.kind))
        .cloned()
        .unwrap_or_else(|| panic!("the admin's schema has no {}: {schema}", s.kind));
    let defs = service["defs"].clone();
    let node = get(
        s,
        &format!(
            "/api/v1/system/settings/nodes/{}?service={}",
            s.node, s.kind
        ),
    )
    .await;
    let pins: Vec<String> = node["applied"]["pins"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| p.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let pending_before: Vec<Value> = node["applied"]["pending_restart"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut values = Map::new();
    for e in node["settings"].as_array().into_iter().flatten() {
        if let Some(k) = e["key"].as_str() {
            values.insert(k.to_string(), e["value"].clone());
        }
    }

    let mut report = LiveSweep::default();
    let mut changes = Vec::new();
    for k in service["keys"].as_array().into_iter().flatten() {
        let key = k["key"].as_str().unwrap_or_default().to_string();
        if k["apply"] != "live" {
            continue;
        }
        let why = if k["lifeline"] == true {
            Some("a lifeline")
        } else if k["collection"] == true {
            Some("a list or table")
        } else if pins.contains(&key) {
            Some("pinned on the node")
        } else if s.keep.contains(&key.as_str()) {
            Some("the test relies on it")
        } else {
            None
        };
        if let Some(why) = why {
            report.skipped.push((key, why));
            continue;
        }
        let now = values
            .get(&key)
            .cloned()
            .filter(|v| !v.is_null())
            .or_else(|| k.get("default").cloned())
            .unwrap_or(Value::Null);
        // A secret is given a new one, unless the test relies on it.
        let made = if k["secret"] == true {
            let shape = shape(&k["schema"], &defs);
            if shape.get("type").and_then(Value::as_str) == Some("string") {
                Ok(json!(format!("live-{}", uuid::Uuid::new_v4().simple())))
            } else {
                Err("a secret that is not a string")
            }
        } else {
            changed(&shape(&k["schema"], &defs), k["format"].as_str(), &now)
        };
        match made {
            Ok(value) => {
                let change = change_for(s.kind, s.node, k, value);
                let (code, body) = send(
                    s,
                    "POST",
                    "/api/v1/system/settings/validate",
                    json!({ "changes": [change] }),
                )
                .await;
                if code == 200
                    && body["valid"] == true
                    && body["restart"].as_array().is_none_or(Vec::is_empty)
                {
                    changes.push((key, change));
                } else {
                    report.refused.push((key, body["problems"].to_string()));
                }
            }
            Err(why) => report.skipped.push((key, why)),
        }
    }

    // One change for all; if the whole is refused (two values each fine
    // alone), one at a time.
    let all: Vec<Value> = changes.iter().map(|(_, c)| c.clone()).collect();
    let (code, body) = send(
        s,
        "PUT",
        "/api/v1/system/settings",
        json!({ "changes": all }),
    )
    .await;
    if code == 200 {
        report.changed = changes.into_iter().map(|(k, _)| k).collect();
    } else {
        for (key, change) in changes {
            let (code, body) = send(
                s,
                "PUT",
                "/api/v1/system/settings",
                json!({ "changes": [change] }),
            )
            .await;
            if code == 200 {
                report.changed.push(key);
            } else {
                report.refused.push((key, body.to_string()));
            }
        }
        let _ = body;
    }
    // A service with nothing live the sweep can change (the media server
    // before L3) has nothing to prove yet; one whose every change was
    // refused does.
    if report.changed.is_empty() {
        assert!(
            report.refused.is_empty(),
            "{}: every live key's change was refused: {report:?}",
            s.kind
        );
        return report;
    }

    // The node takes the store's version, with nothing new pending and no
    // error, and serves.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    loop {
        let n = get(
            s,
            &format!(
                "/api/v1/system/settings/nodes/{}?service={}",
                s.node, s.kind
            ),
        )
        .await;
        let applied = &n["applied"];
        if let Some(err) = applied["error"].as_str() {
            panic!(
                "{} refused its live settings: {err}\nchanged: {:?}",
                s.kind, report.changed
            );
        }
        let pending: Vec<Value> = applied["pending_restart"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let new_pending: Vec<_> = pending
            .iter()
            .filter(|p| !pending_before.contains(p))
            .collect();
        assert!(
            new_pending.is_empty(),
            "{}: live keys held back as pending a restart: {new_pending:?}",
            s.kind
        );
        if applied["version"].as_i64().is_some()
            && applied["version"] == n["version"]
            && applied["behind"] == false
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{} never took version {} ({} keys changed): {applied}",
            s.kind,
            n["version"],
            report.changed.len()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // Still serving after taking them: a change applied later than the
    // version reported would show here.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        (s.healthy)().await,
        "{} stopped serving after taking {:?}",
        s.kind,
        report.changed
    );
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_made_from_its_shape() {
        let defs = json!({ "Mode": { "type": "string", "enum": ["a", "b"] } });
        assert_eq!(
            changed(
                &shape(&json!({"$ref": "#/$defs/Mode"}), &defs),
                None,
                &json!("a")
            ),
            Ok(json!("b"))
        );
        assert_eq!(
            changed(&json!({"type": "boolean"}), None, &json!(true)),
            Ok(json!(false))
        );
        assert_eq!(
            changed(&json!({"type": "integer", "maximum": 5}), None, &json!(5)),
            Ok(json!(4))
        );
        let optional = shape(&json!({"type": ["integer", "null"], "minimum": 0}), &defs);
        assert_eq!(changed(&optional, None, &Value::Null), Ok(json!(30)));
        assert!(changed(&json!({"type": "string"}), Some("url"), &json!("http://x")).is_err());
        assert_eq!(
            changed(&json!({"type": "string"}), None, &json!("x")),
            Ok(json!("x-live"))
        );
        let id = changed(
            &json!({"type": "string"}),
            None,
            &json!("tenant-00000000-0000-0000-0000-000000000000"),
        )
        .unwrap();
        assert!(
            id.as_str().unwrap().starts_with("tenant-") && uuid_at(id.as_str().unwrap()) == Some(7)
        );
        let one_of = shape(
            &json!({"oneOf": [{"const": "x", "type": "string"}, {"const": "y", "type": "string"}]}),
            &defs,
        );
        assert_eq!(changed(&one_of, None, &json!("x")), Ok(json!("y")));
    }
}
