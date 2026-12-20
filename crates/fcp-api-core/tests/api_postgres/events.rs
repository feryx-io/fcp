//! Every event, every tenant (docs/DEEP_TESTING_2.md D3).
//!
//! One event of each type in `PlatformEvent::EVENT_TYPES` is made for
//! tenant B, from the type alone: its fields are filled as serde asks for
//! them, every `tenant_id` naming B. Then:
//!
//! - the event says it is B's (`PlatformEvent::tenant_id`) whenever it
//!   carries B's id, and SNMP reads the same tenant from it, since each
//!   channel decides by them;
//! - tenant A's webhook, which takes every event, hears none of them, and
//!   B's hears exactly the types its filter names;
//! - a destination filtered to tenant A passes none of them;
//! - tenant A's user on `/me/events` hears none of them.
//!
//! A new event type is covered the day it is added to the list.

use super::*;
use std::collections::BTreeSet;
use std::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

const PLACEHOLDER: &str = "d3";

/// The paths of the placeholders in `v`, in order, and of its objects.
fn walk(
    v: &Value,
    at: &mut Vec<String>,
    leaves: &mut Vec<Vec<String>>,
    objects: &mut Vec<Vec<String>>,
) {
    match v {
        Value::String(s) if s == PLACEHOLDER => leaves.push(at.clone()),
        Value::Object(o) => {
            objects.push(at.clone());
            for (k, v) in o {
                at.push(k.clone());
                walk(v, at, leaves, objects);
                at.pop();
            }
        }
        _ => {}
    }
}

fn slot<'a>(root: &'a mut Value, path: &[String]) -> &'a mut Value {
    path.iter().fold(root, |v, k| &mut v[k.as_str()])
}

fn without(doc: &Value, path: &[String]) -> Value {
    let mut d = doc.clone();
    let (last, parent) = path.split_last().expect("a field");
    if let Some(o) = slot(&mut d, parent).as_object_mut() {
        o.remove(last);
    }
    d
}

fn parse(doc: &Value) -> Result<PlatformEvent, String> {
    serde_json::from_value::<PlatformEvent>(doc.clone()).map_err(|e| {
        let m = e.to_string();
        // serde_json adds where in the text; a Value has no text.
        m.split(" at line ").next().unwrap_or(&m).to_string()
    })
}

/// Whether the field at `path` holds a value serde takes: the document
/// fails as it does without the field (serde reports a missing field only
/// once every present one has been read), or no longer fails on it.
fn takes(doc: &Value, path: &[String]) -> bool {
    let with = parse(doc);
    let field = path.last().map(String::as_str).unwrap_or("");
    match (with, parse(&without(doc, path))) {
        (Ok(_), _) => true,
        (Err(a), Err(b)) if a == b => true,
        (Err(a), _) => {
            a.starts_with("missing field `") && !a.starts_with(&format!("missing field `{field}`"))
        }
    }
}

/// One `name` event for `tenant`, built from its type alone: missing
/// fields added where serde misses them, and each placeholder serde will
/// not take given a value of a kind it does. `PlatformEvent` is internally
/// tagged, so serde's errors carry no path: the field it stopped at is
/// found by `takes`.
pub(super) fn event_of(name: &str, tenant: &TenantId) -> Result<PlatformEvent, String> {
    let (family, kind) = name.split_once('.').ok_or("no family")?;
    let mut tags = vec![(family.to_string(), kind.to_string())];
    // A type named outside its family (`emergency.notification_failed` is
    // a call event): every family, with the name joined.
    if let Err(m) = parse(&json!({"event_type": "?"})) {
        if let Some(list) = m.split("expected one of ").nth(1) {
            for tag in list.split('`').skip(1).step_by(2) {
                tags.push((tag.to_string(), format!("{family}_{kind}")));
                tags.push((tag.to_string(), kind.to_string()));
            }
        }
    }
    // A type named otherwise in its family (`voicemail.transcribed` is
    // `message_transcribed`): the family's types that end in the name.
    if let Err(m) = parse(&json!({"event_type": family, "type": "?"})) {
        if let Some(list) = m.split("expected one of ").nth(1) {
            for ty in list.split('`').skip(1).step_by(2) {
                if ty.ends_with(&format!("_{kind}")) {
                    tags.insert(1, (family.to_string(), ty.to_string()));
                }
            }
        }
    }
    let mut last = String::new();
    for (tag, ty) in tags {
        match build(&tag, &ty, tenant) {
            Ok(event) if event.event_type_name() == name => return Ok(event),
            Ok(_) => {}
            Err(e) => {
                if last.is_empty() {
                    last = e;
                }
            }
        }
    }
    Err(format!("{name}: {last}"))
}

fn build(tag: &str, ty: &str, tenant: &TenantId) -> Result<PlatformEvent, String> {
    let b = json!(tenant.as_uuid().to_string());
    let mut doc = json!({"event_type": tag, "type": ty, "tenant_id": b});
    let values = [
        json!("00000000-0000-0000-0000-00000000d3d3"),
        json!(0),
        json!(false),
        json!([]),
        json!({}),
        json!("a"),
        json!({"secs_since_epoch": 0, "nanos_since_epoch": 0}),
        json!("2026-12-20T00:00:00Z"),
        json!("192.0.2.1:5060"),
    ];
    for _ in 0..400 {
        let message = match parse(&doc) {
            Ok(event) => return Ok(event),
            Err(m) => m,
        };
        if message.contains("unknown variant") && message.contains(&format!("`{tag}`")) {
            return Err(message);
        }
        let (mut leaves, mut objects) = (Vec::new(), Vec::new());
        walk(&doc, &mut Vec::new(), &mut leaves, &mut objects);
        if let Some(field) = message
            .strip_prefix("missing field `")
            .and_then(|r| r.split('`').next())
        {
            // The object that lacks it: the one where adding it moves on,
            // the deepest first.
            objects.sort_by_key(|o| std::cmp::Reverse(o.len()));
            let fill = if field.ends_with("tenant_id") {
                b.clone()
            } else {
                json!(PLACEHOLDER)
            };
            let mut moved = false;
            for o in &objects {
                let mut candidate = doc.clone();
                if let Some(map) = slot(&mut candidate, o).as_object_mut() {
                    if map.contains_key(field) {
                        continue;
                    }
                    map.insert(field.to_string(), fill.clone());
                }
                if parse(&candidate).err().as_ref() != Some(&message) {
                    doc = candidate;
                    moved = true;
                    break;
                }
            }
            if !moved {
                return Err(message);
            }
            continue;
        }
        // The first placeholder serde will not take, given what it takes.
        let Some(spot) = leaves.iter().find(|l| !takes(&doc, l)).cloned() else {
            return Err(message);
        };
        let mut choices: Vec<Value> = Vec::new();
        if let Some(rest) = message.split("expected one of `").nth(1) {
            choices.push(json!(rest.split('`').next().unwrap_or("")));
        }
        if let Some(rest) = message.split("expected `").nth(1) {
            choices.push(json!(rest.split('`').next().unwrap_or("")));
        }
        choices.extend(values.iter().cloned());
        let mut fixed = false;
        for v in choices {
            let mut candidate = doc.clone();
            *slot(&mut candidate, &spot) = v;
            if takes(&candidate, &spot) {
                doc = candidate;
                fixed = true;
                break;
            }
        }
        if !fixed {
            return Err(format!("{}: {message}", spot.join(".")));
        }
    }
    Err("no event after 400 tries".into())
}

/// A webhook receiver: the event types it was sent.
async fn receiver() -> (String, Arc<Mutex<Vec<String>>>) {
    use axum::routing::post;
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let s = Arc::clone(&seen);
    let app = Router::new().route(
        "/",
        post(move |headers: HeaderMap| {
            let s = Arc::clone(&s);
            async move {
                let event = headers
                    .get("x-fcp-event")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                s.lock().unwrap().push(event);
                StatusCode::OK
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    (url, seen)
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next_frame(ws: &mut Socket) -> String {
    tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("a frame in time")
        .unwrap()
        .unwrap()
        .to_text()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn no_tenant_hears_another_tenants_events() {
    let Some(app) = App::with_private_webhooks().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping PostgreSQL API handler test");
        return;
    };
    let (a, b) = (app.tenant_a, app.tenant_b);
    let mut wrong: Vec<String> = Vec::new();

    // One of every event, B's.
    let mut events: Vec<(&str, PlatformEvent)> = Vec::new();
    let mut platform_only: Vec<&str> = Vec::new();
    for name in PlatformEvent::EVENT_TYPES {
        let event = match event_of(name, &b) {
            Ok(made) => made,
            Err(e) => {
                wrong.push(format!("could not make one: {e}"));
                continue;
            }
        };
        if event.event_type_name() != *name {
            wrong.push(format!("{name} made as {}", event.event_type_name()));
            continue;
        }
        let payload = serde_json::to_value(&event).unwrap();
        let carries_b = payload.to_string().contains(&b.as_uuid().to_string());
        match event.tenant_id() {
            Some(t) if *t == b => {}
            Some(t) => wrong.push(format!("{name} carries B's id but says it is {t}'s")),
            None if carries_b => wrong.push(format!(
                "{name} carries B's id but names no tenant: B's webhooks miss it, and a destination filtered to another tenant passes it"
            )),
            None => platform_only.push(name),
        }
        // SNMP reads the tenant from the payload as it is sent.
        if let Some(prepared) = fcp_snmp::events::prepare(name, &payload) {
            let theirs = prepared.tenant_id.clone();
            if event.tenant_id().is_some() && theirs != Some(b.to_string()) {
                wrong.push(format!(
                    "{name}: SNMP reads its tenant as {theirs:?}, not B's"
                ));
            }
            let filter = fcp_core::snmp::SnmpFilter {
                tenants: vec![a],
                include: vec![format!("{}.*", name.split('.').next().unwrap())],
                ..Default::default()
            };
            if event.tenant_id().is_some()
                && fcp_snmp::filter::passes(&filter, &prepared, prepared.severity, "events")
            {
                wrong.push(format!("{name} passes a destination filtered to tenant A"));
            }
        }
        events.push((name, event));
    }

    // Webhooks: A's takes everything, B's every other type.
    let (a_url, a_seen) = receiver().await;
    let (b_url, b_seen) = receiver().await;
    let b_hdr = b.to_string();
    let made_a = app
        .admin(
            Method::POST,
            "/api/v1/webhooks",
            Some(json!({"url": a_url})),
        )
        .await;
    assert!(made_a.status.is_success(), "{}", made_a.text);
    let b_types: BTreeSet<&str> = events
        .iter()
        .map(|(n, _)| *n)
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, n)| n)
        .collect();
    let made_b = app
        .send(
            Method::POST,
            "/api/v1/webhooks",
            &[(AUTH_HEADER, BEARER), ("x-fcp-tenant-id", b_hdr.as_str())],
            Some(json!({"url": b_url, "events": b_types})),
        )
        .await;
    assert!(made_b.status.is_success(), "{}", made_b.text);
    let dispatcher = app
        .state
        .webhook_dispatcher
        .clone()
        .expect("a webhook dispatcher");
    for (_, event) in &events {
        dispatcher.dispatch(event).await;
    }
    let heard_a = a_seen.lock().unwrap().clone();
    if !heard_a.is_empty() {
        wrong.push(format!("tenant A's webhook heard B's {heard_a:?}"));
    }
    let heard_b: BTreeSet<String> = b_seen.lock().unwrap().iter().cloned().collect();
    let expected_b: BTreeSet<String> = events
        .iter()
        .filter(|(n, e)| b_types.contains(n) && e.tenant_id().is_some())
        .map(|(n, _)| n.to_string())
        .collect();
    if heard_b != expected_b {
        wrong.push(format!(
            "B's webhook heard {} of the {} its filter names: missing {:?}, extra {:?}",
            heard_b.len(),
            expected_b.len(),
            expected_b.difference(&heard_b).collect::<Vec<_>>(),
            heard_b.difference(&expected_b).collect::<Vec<_>>()
        ));
    }

    // /me/events: A's user hears none of B's, then their own.
    let alice = app.create_user_with_role("events-alice", "end_user").await;
    let jwt = session(&app, "events-alice").await;
    let port = app.serve().await;
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/api/v1/me/events"))
            .await
            .unwrap();
    ws.send(Message::Text(
        json!({"type": "auth", "token": jwt}).to_string(),
    ))
    .await
    .unwrap();
    assert!(next_frame(&mut ws).await.contains("auth_ok"));
    assert!(next_frame(&mut ws).await.contains("connected"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    for (_, event) in &events {
        app.event_bus.publish(event.clone()).await.ok();
    }
    let own = PlatformEvent::User(fcp_events::UserEvent::CallingChanged {
        user_id: alice.clone(),
        username: "events-alice".into(),
        tenant_id: a,
        timestamp: SystemTime::now(),
    });
    app.event_bus.publish(own).await.ok();
    let first = next_frame(&mut ws).await;
    if !first.contains(&alice) {
        wrong.push(format!("tenant A's user on /me/events heard B's: {first}"));
    }

    eprintln!(
        "event probe: {} event types made, {} name no tenant (the platform's)",
        events.len(),
        platform_only.len()
    );
    assert!(
        wrong.is_empty(),
        "{} disagreements:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    app.finish().await;
}
