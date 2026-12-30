//! The settings store's API (docs/CONFIGURATION_IN_DATABASE.md §3, C2a),
//! route by route: the catalog, changes checked against it and against the
//! services' own checks, secrets sealed and never shown, the layers a
//! scope allows, the admin's own lifelines typed back, history and revert,
//! the event and the audit row.

use super::*;
use fcp_core::settings::SettingsStore;

/// Seed the admin's record of a node, as its beacon would.
async fn seen(app: &App, id: &str, kind: &str) {
    sqlx::query(
        "INSERT INTO service_instances (site_id, id, kind, host, version, first_seen,
                                        last_seen, up, stopped, last)
         VALUES ('', $1, $2, 'h', '1', now(), now(), true, false, '{}')",
    )
    .bind(id)
    .bind(kind)
    .execute(app.storage.pool())
    .await
    .unwrap();
}

fn find<'a>(services: &'a Value, kind: &str, key: &str) -> &'a Value {
    services
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind"] == kind)
        .and_then(|s| {
            s["settings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|k| k["key"] == key)
        })
        .unwrap_or_else(|| panic!("{kind} {key}"))
}

#[tokio::test]
async fn settings_are_changed_by_key_checked_and_kept_with_their_history() {
    let app = require_app!();
    seen(&app, "cm-1", "call_manager").await;
    seen(&app, "cm-2", "call_manager").await;
    let mut events = fcp_events::EventSubscriber::subscribe(
        app.event_bus.as_ref(),
        fcp_events::EventFilter::new(),
    )
    .await
    .expect("subscribe");

    // The catalog: one service's keys, with their marks and schemas.
    let schema = app
        .admin(
            Method::GET,
            "/api/v1/system/settings/schema?service=call-manager",
            None,
        )
        .await;
    assert_eq!(schema.status, StatusCode::OK, "{}", schema.text);
    let services = schema.json["services"].as_array().unwrap();
    assert_eq!(services.len(), 1);
    let keys = services[0]["keys"].as_array().unwrap();
    let bind = keys
        .iter()
        .find(|k| k["key"] == "http.bind_address")
        .unwrap();
    assert_eq!(bind["scope"], "node");
    assert_eq!(bind["apply"], "live");
    assert_eq!(bind["layers"], json!(["service", "node"]));
    assert!(
        keys.iter().all(|k| k["key"] != "events.webhooks"),
        "content"
    );
    assert_eq!(bind["lifeline"], false);
    // What the store does not take is listed beside it, with why (C4).
    let not_stored = services[0]["not_stored"].as_array().unwrap();
    let webhooks = not_stored
        .iter()
        .find(|k| k["key"] == "events.webhooks")
        .expect("content listed");
    assert_eq!(webhooks["mode"], "content");
    assert!(webhooks["why"].as_str().unwrap().starts_with("Records"));
    assert!(not_stored.iter().any(|k| k["mode"] == "bootstrap"));
    assert!(not_stored
        .iter()
        .all(|n| keys.iter().all(|k| k["key"] != n["key"])));
    let all = app
        .admin(Method::GET, "/api/v1/system/settings/schema", None)
        .await;
    assert!(all.json["services"].as_array().unwrap().len() >= 16);
    // The admin's own lifelines are marked.
    let admin = all.json["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind"] == "admin")
        .unwrap();
    let lifelines: Vec<&str> = admin["keys"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|k| k["lifeline"] == true)
        .map(|k| k["key"].as_str().unwrap())
        .collect();
    assert!(lifelines.contains(&"api.auth_token"), "{lifelines:?}");
    assert!(lifelines.contains(&"api.bind_address"), "{lifelines:?}");

    // Refused, each with why: bootstrap, a key deleted as never read
    // (`docs/SETTINGS_AUDIT.md` §5), content, an unknown key, a platform key
    // per kind, a value of the wrong type.
    for (change, why) in [
        (
            json!({"layer": "service", "service": "sbc", "key": "redis_url", "value": "redis://x"}),
            "bootstrap",
        ),
        (
            json!({"layer": "service", "service": "call-manager", "key": "events.redis_channel", "value": "x"}),
            "not a setting",
        ),
        (
            json!({"layer": "service", "service": "call-manager", "key": "events.webhooks", "value": []}),
            "records",
        ),
        (
            json!({"layer": "service", "service": "call-manager", "key": "nope.nothing", "value": 1}),
            "not a setting",
        ),
        (
            json!({"layer": "service", "service": "call-manager", "key": "events.server_url", "value": "http://e"}),
            "platform setting",
        ),
        (
            json!({"layer": "node", "target": "cm-2", "key": "http.bind_address", "value": 8084}),
            "http.bind_address",
        ),
    ] {
        let res = app
            .admin(
                Method::PUT,
                "/api/v1/system/settings",
                Some(json!({ "changes": [change] })),
            )
            .await;
        assert_eq!(
            res.status,
            StatusCode::BAD_REQUEST,
            "{change}: {}",
            res.text
        );
        assert!(res.text.contains(why), "{why}: {}", res.text);
    }

    // The service's own check, per node: a call manager's non-loopback
    // listener needs its API token. Validate says so and saves nothing.
    let public_bind = json!({
        "layer": "node", "target": "cm-2", "key": "http.bind_address", "value": "10.0.0.2:8084"
    });
    let check = app
        .admin(
            Method::POST,
            "/api/v1/system/settings/validate",
            Some(json!({ "changes": [public_bind.clone()] })),
        )
        .await;
    assert_eq!(check.status, StatusCode::OK, "{}", check.text);
    assert_eq!(check.json["valid"], false, "{}", check.text);
    let problem = check.json["problems"][0].as_str().unwrap();
    assert!(
        problem.starts_with("call-manager on node cm-2 would refuse"),
        "{problem}"
    );
    let refused = app
        .admin(
            Method::PUT,
            "/api/v1/system/settings",
            Some(json!({ "changes": [public_bind.clone()] })),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.text);

    // With the token, as a secret, and the platform's events server: valid.
    // The listener moves live (`docs/LIVE_SETTINGS.md` L5); the node's SIP
    // pool, saved with it, waits for a restart.
    let change = json!({ "changes": [
        public_bind,
        {"layer": "node", "target": "cm-2", "key": "storage.max_connections", "value": 7},
        {"layer": "service", "service": "call-manager", "key": "http.api_token", "value": "s3cret-node-token"},
        {"layer": "platform", "key": "events.server_url", "value": "http://events:8081/ingest"},
        {"layer": "platform", "key": "events.auth_token", "reference": "gcp-sm://projects/p/secrets/events"},
    ]});
    let check = app
        .admin(
            Method::POST,
            "/api/v1/system/settings/validate",
            Some(change.clone()),
        )
        .await;
    assert_eq!(check.json["valid"], true, "{}", check.text);
    assert_eq!(
        check.json["restart"],
        json!([{"node": "cm-2", "kind": "call-manager", "keys": ["storage.max_connections"]}])
    );
    assert_eq!(
        app.storage.settings_version().await.unwrap(),
        0,
        "validate saves nothing"
    );
    let saved = app
        .admin(Method::PUT, "/api/v1/system/settings", Some(change))
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert!(!saved.text.contains("s3cret-node-token"), "{}", saved.text);
    let first = saved.json["change"]["id"].as_i64().unwrap();
    assert_eq!(saved.json["change"]["actor"], "static_token");
    assert_eq!(saved.json["change"]["entries"].as_array().unwrap().len(), 5);
    assert_eq!(saved.json["restart"][0]["node"], "cm-2");

    // Announced and audited by its keys, never a secret.
    let said = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.next().await {
                Some(PlatformEvent::System(SystemEvent::SettingsChanged {
                    change_id,
                    keys,
                    restart_nodes,
                    ..
                })) => return Some((change_id, keys, restart_nodes)),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(said.0, first);
    assert!(said.1.contains(&"platform:events.server_url".to_string()));
    assert_eq!(said.2, vec!["cm-2".to_string()]);
    let audited = wait_for_audit(
        &app,
        "/api/v1/audit-log?action=PUT%20/api/v1/system/settings",
        |e| e["status"] == 200,
    )
    .await;
    assert_eq!(audited["detail"]["change"], first, "{audited}");
    assert!(!audited.to_string().contains("s3cret"), "{audited}");

    // The effective settings: the kind's and the node's, with sources;
    // the secret as set, never its value; the reference shown.
    let effective = app
        .admin(
            Method::GET,
            "/api/v1/system/settings?service=call-manager",
            None,
        )
        .await;
    assert_eq!(effective.status, StatusCode::OK, "{}", effective.text);
    assert_eq!(effective.json["version"], first);
    assert!(!effective.text.contains("s3cret"), "{}", effective.text);
    let services = &effective.json["services"];
    let url = find(services, "call-manager", "events.server_url");
    assert_eq!(url["value"], "http://events:8081/ingest");
    assert_eq!(url["source"]["layer"], "platform");
    let token = find(services, "call-manager", "http.api_token");
    assert_eq!(token["secret"], true);
    assert_eq!(token["set"], true);
    assert!(token["value"].is_null());
    let reference = find(services, "call-manager", "events.auth_token");
    assert_eq!(reference["reference"], "gcp-sm://projects/p/secrets/events");
    let bind = find(services, "call-manager", "http.bind_address");
    assert_eq!(bind["set"], false, "the kind's own is the default");
    assert_eq!(bind["nodes"][0]["node"], "cm-2");
    assert_eq!(bind["nodes"][0]["value"], "10.0.0.2:8084");
    let node = app
        .admin(Method::GET, "/api/v1/system/settings/nodes/cm-2", None)
        .await;
    assert_eq!(node.status, StatusCode::OK, "{}", node.text);
    assert_eq!(node.json["kind"], "call-manager");
    assert_eq!(node.json["known"], true);
    let mine = node.json["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["key"] == "http.bind_address")
        .unwrap();
    assert_eq!(mine["value"], "10.0.0.2:8084");
    assert_eq!(mine["source"], json!({"layer": "node", "target": "cm-2"}));
    let nobody = app
        .admin(Method::GET, "/api/v1/system/settings/nodes/nobody", None)
        .await;
    assert_eq!(nobody.status, StatusCode::NOT_FOUND, "{}", nobody.text);

    // The admin's own lifelines are typed back: the admin's API needs its
    // token once anything under [api] is set (the service's own check),
    // and the token is a lifeline.
    let size = json!({"layer": "platform", "key": "api.firmware.max_image_mb", "value": 2048});
    let without = app
        .admin(
            Method::PUT,
            "/api/v1/system/settings",
            Some(json!({ "changes": [size.clone()] })),
        )
        .await;
    assert_eq!(without.status, StatusCode::BAD_REQUEST, "{}", without.text);
    assert!(
        without.text.contains("api.auth_token must be set"),
        "{}",
        without.text
    );
    let lifeline =
        json!({"layer": "platform", "key": "api.auth_token", "value": "s3cret-admin-token"});
    let check = app
        .admin(
            Method::POST,
            "/api/v1/system/settings/validate",
            Some(json!({ "changes": [size.clone(), lifeline.clone()] })),
        )
        .await;
    assert_eq!(check.json["valid"], true, "{}", check.text);
    assert_eq!(
        check.json["confirm_required"],
        json!(["platform:api.auth_token"])
    );
    let unconfirmed = app
        .admin(
            Method::PUT,
            "/api/v1/system/settings",
            Some(json!({ "changes": [size.clone(), lifeline.clone()] })),
        )
        .await;
    assert_eq!(
        unconfirmed.status,
        StatusCode::BAD_REQUEST,
        "{}",
        unconfirmed.text
    );
    assert!(unconfirmed.text.contains("confirm"), "{}", unconfirmed.text);
    let mut confirmed = lifeline.clone();
    confirmed["confirm"] = json!("s3cret-admin-token");
    let second = app
        .admin(
            Method::PUT,
            "/api/v1/system/settings",
            Some(json!({ "changes": [size, confirmed] })),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text);
    let second_id = second.json["change"]["id"].as_i64().unwrap();
    assert!(second_id > first);

    // History, newest first, by page; one change by its number.
    let page = app
        .admin(Method::GET, "/api/v1/system/settings/history?limit=1", None)
        .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text);
    assert_eq!(page.body["total"], 2);
    assert_eq!(page.json[0]["id"], second_id);
    let cursor = page.body["next_cursor"].as_str().unwrap().to_string();
    let rest = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/settings/history?limit=1&cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(rest.json[0]["id"], first, "{}", rest.text);
    assert!(rest.body["next_cursor"].is_null());
    let one = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/settings/history/{first}"),
            None,
        )
        .await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.text);
    let secret_entry = one.json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["key"] == "http.api_token")
        .unwrap();
    assert_eq!(secret_entry["secret"], true);
    assert!(secret_entry["new_value"].is_null());
    assert!(!one.text.contains("s3cret"), "{}", one.text);
    let missing = app
        .admin(Method::GET, "/api/v1/system/settings/history/999999", None)
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // Removed layer by layer, each a change of its own.
    let node_gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/settings/node/cm-2/http.bind_address",
            None,
        )
        .await;
    assert_eq!(node_gone.status, StatusCode::OK, "{}", node_gone.text);
    let again = app
        .admin(
            Method::DELETE,
            "/api/v1/system/settings/node/cm-2/http.bind_address",
            None,
        )
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.text);
    let kind_set = app
        .admin(
            Method::PUT,
            "/api/v1/system/settings",
            Some(json!({ "changes": [
                {"layer": "service", "service": "call-manager", "key": "sip.tcp_bind", "value": "127.0.0.1:5094"}
            ]})),
        )
        .await;
    assert_eq!(kind_set.status, StatusCode::OK, "{}", kind_set.text);
    let restarts: Vec<&str> = kind_set.json["restart"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["node"].as_str().unwrap())
        .collect();
    assert_eq!(restarts, vec!["cm-1", "cm-2"], "every call manager");
    let kind_gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/settings/service/call-manager/sip.tcp_bind",
            None,
        )
        .await;
    assert_eq!(kind_gone.status, StatusCode::OK, "{}", kind_gone.text);
    // A lifeline's removal is typed back too, by its key.
    let token_gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/settings/platform/api.firmware.max_image_mb",
            None,
        )
        .await;
    assert_eq!(token_gone.status, StatusCode::OK, "{}", token_gone.text);
    let lifeline_gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/settings/platform/api.auth_token",
            None,
        )
        .await;
    assert_eq!(
        lifeline_gone.status,
        StatusCode::BAD_REQUEST,
        "{}",
        lifeline_gone.text
    );
    let lifeline_gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/settings/platform/api.auth_token?confirm=api.auth_token",
            None,
        )
        .await;
    assert_eq!(
        lifeline_gone.status,
        StatusCode::OK,
        "{}",
        lifeline_gone.text
    );

    // Revert: a change that set a secret cannot put its old value back,
    // so it is refused unless the secrets are left as they are.
    let revert = format!("/api/v1/system/settings/history/{first}/revert");
    let refused = app.admin(Method::POST, &revert, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(refused.text.contains("http.api_token"), "{}", refused.text);
    let reverted = app
        .admin(Method::POST, &revert, Some(json!({ "skip_secrets": true })))
        .await;
    assert_eq!(reverted.status, StatusCode::OK, "{}", reverted.text);
    assert_eq!(reverted.json["change"]["reverts"], first);
    let url_gone = app
        .admin(
            Method::GET,
            "/api/v1/system/settings?service=call-manager",
            None,
        )
        .await;
    let url = find(
        &url_gone.json["services"],
        "call-manager",
        "events.server_url",
    );
    assert_eq!(url["set"], false, "{url}");
    let token = find(&url_gone.json["services"], "call-manager", "http.api_token");
    assert_eq!(token["set"], true, "the secret is left as it is");

    // A tenant's administrator reaches none of it.
    app.create_user_with_role("ta", "tenant_admin").await;
    let jwt = app.login("ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, path) in [
        (Method::GET, "/api/v1/system/settings"),
        (Method::GET, "/api/v1/system/settings/schema"),
        (Method::GET, "/api/v1/system/settings/history"),
    ] {
        let res = app.send_as(&jwt, method, path, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{path}: {}", res.text);
    }
    app.finish().await;
}

/// Wait for a `system.settings_changed` and return its change.
async fn settings_changed(events: &mut fcp_events::EventStream) -> i64 {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.next().await {
                Some(PlatformEvent::System(SystemEvent::SettingsChanged { change_id, .. })) => {
                    return change_id
                }
                Some(_) => continue,
                None => panic!("the bus closed"),
            }
        }
    })
    .await
    .expect("system.settings_changed")
}

fn import(toml: &str, kind: Option<&str>, node: Option<&str>, dry_run: bool) -> Value {
    json!({ "toml": toml, "kind": kind, "node": node, "dry_run": dry_run })
}

/// C2b: a service's file imported by §2.7's rule (what differs from the
/// default, platform values first come first served, node values per
/// node, the rest left out with why), a disagreement kept as a conflict
/// and settled, the whole store exported as TOML and taken back; the old
/// store's rows no longer taken.
#[tokio::test]
async fn settings_are_imported_exported_and_their_conflicts_settled() {
    let app = require_app!();
    seen(&app, "cm-1", "call_manager").await;
    let mut events = fcp_events::EventSubscriber::subscribe(
        app.event_bus.as_ref(),
        fcp_events::EventFilter::new(),
    )
    .await
    .expect("subscribe");
    let path = "/api/v1/system/settings/import";
    let cm1 = r#"
        [storage]
        database_url = "postgres://db/fcp"
        max_connections = 7
        [events]
        server_url = "http://events-a:8090/ingest"
        [http]
        bind_address = "127.0.0.1:8091"
        [b2bua.session_timer]
        enabled = true
    "#;

    // Dry: what it would write, nothing saved.
    let dry = app
        .admin(
            Method::POST,
            path,
            Some(import(cm1, Some("call-manager"), Some("cm-1"), true)),
        )
        .await;
    assert_eq!(dry.status, StatusCode::OK, "{}", dry.text);
    assert_eq!(dry.json["dry_run"], true);
    assert!(dry.json["change"].is_null(), "{}", dry.text);
    let version = |v: &Response| v.json["version"].as_i64().unwrap();
    let before = app
        .admin(Method::GET, "/api/v1/system/settings", None)
        .await;
    assert_eq!(version(&before), 0, "{}", before.text);

    // Imported: the platform's, the kind's and the node's; bootstrap and
    // never-read keys left out, each with why.
    let first = app
        .admin(
            Method::POST,
            path,
            Some(import(cm1, Some("call-manager"), Some("cm-1"), false)),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text);
    let change = first.json["change"]["id"].as_i64().expect("a change");
    assert_eq!(settings_changed(&mut events).await, change);
    let writes: Vec<String> = first.json["writes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            format!(
                "{} {} {}",
                w["layer"].as_str().unwrap(),
                w["target"].as_str().unwrap(),
                w["key"].as_str().unwrap()
            )
        })
        .collect();
    for want in [
        "platform  events.server_url",
        "node cm-1 http.bind_address",
        "node cm-1 storage.max_connections",
        "service call-manager b2bua.session_timer.enabled",
    ] {
        assert!(writes.contains(&want.to_string()), "{want}: {writes:?}");
    }
    let skipped = first.json["skipped"].to_string();
    assert!(
        skipped.contains("storage.database_url") && skipped.contains("bootstrap"),
        "{skipped}"
    );
    assert_eq!(first.json["restart"][0]["node"], "cm-1", "{}", first.text);
    let audited = wait_for_audit(
        &app,
        "/api/v1/audit-log?action=POST%20/api/v1/system/settings/import",
        |e| e["status"] == 200 && e["detail"]["change"].is_number(),
    )
    .await;
    assert_eq!(audited["detail"]["change"], change, "{audited}");

    // A second node disagrees on the platform's value: the first stands,
    // the disagreement is a conflict; its own address is its own.
    let cm2 = r#"
        [events]
        server_url = "http://events-b:8090/ingest"
        [http]
        bind_address = "127.0.0.1:8092"
    "#;
    let second = app
        .admin(
            Method::POST,
            path,
            Some(import(cm2, Some("call-manager"), Some("cm-2"), false)),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text);
    assert_eq!(
        second.json["conflicts"].as_array().unwrap().len(),
        1,
        "{}",
        second.text
    );
    assert_eq!(
        second.json["conflicts"][0]["kept"],
        "http://events-a:8090/ingest"
    );
    let effective = app
        .admin(
            Method::GET,
            "/api/v1/system/settings?service=call-manager",
            None,
        )
        .await;
    let url = find(
        &effective.json["services"],
        "call-manager",
        "events.server_url",
    );
    assert_eq!(url["value"], "http://events-a:8090/ingest", "{url}");
    let node = app
        .admin(
            Method::GET,
            "/api/v1/system/settings/nodes/cm-2?service=call-manager",
            None,
        )
        .await;
    let bind = node.json["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["key"] == "http.bind_address")
        .unwrap()
        .clone();
    assert_eq!(bind["value"], "127.0.0.1:8092", "{bind}");

    // Listed, and settled: with a value (a change), or kept.
    let open = app
        .admin(Method::GET, "/api/v1/system/settings/conflicts", None)
        .await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.text);
    let conflicts = open.json.as_array().unwrap();
    assert_eq!(conflicts.len(), 1, "{}", open.text);
    let id = conflicts[0]["id"].as_i64().unwrap();
    assert_eq!(conflicts[0]["seen"][0]["node"], "cm-2");
    assert_eq!(
        conflicts[0]["seen"][0]["value"],
        "http://events-b:8090/ingest"
    );
    let settle = format!("/api/v1/system/settings/conflicts/{id}/settle");
    let both = app
        .admin(
            Method::POST,
            &settle,
            Some(json!({ "keep": true, "value": "x" })),
        )
        .await;
    assert_eq!(both.status, StatusCode::BAD_REQUEST, "{}", both.text);
    let settled = app
        .admin(
            Method::POST,
            &settle,
            Some(json!({ "value": "http://events-b:8090/ingest" })),
        )
        .await;
    assert_eq!(settled.status, StatusCode::OK, "{}", settled.text);
    assert_eq!(settled.json["conflict"]["status"], "settled");
    assert_eq!(settled.json["conflict"]["resolution"], "value");
    let settle_change = settled.json["change"]["id"].as_i64().unwrap();
    assert_eq!(settled.json["conflict"]["change_id"], settle_change);
    let again = app
        .admin(Method::POST, &settle, Some(json!({ "keep": true })))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);
    let none_open = app
        .admin(Method::GET, "/api/v1/system/settings/conflicts", None)
        .await;
    assert_eq!(none_open.json, json!([]), "{}", none_open.text);
    let all = app
        .admin(
            Method::GET,
            "/api/v1/system/settings/conflicts?status=all",
            None,
        )
        .await;
    assert_eq!(all.json.as_array().unwrap().len(), 1, "{}", all.text);
    // A third node disagrees again: kept as it is.
    let cm3 = "[events]\nserver_url = \"http://events-c:8090/ingest\"\n";
    let third = app
        .admin(
            Method::POST,
            path,
            Some(import(cm3, Some("call-manager"), None, false)),
        )
        .await;
    let id = third.json["conflicts"][0]["id"].as_i64().unwrap();
    let kept = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/settings/conflicts/{id}/settle"),
            Some(json!({ "keep": true })),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text);
    assert!(kept.json["change"].is_null());

    // Refused as a whole: a value of the wrong type, a document with no
    // kind that is no export, a kind that is none.
    for (body, why) in [
        (
            import(
                "[http]\nbind_address = 8080\n",
                Some("call-manager"),
                None,
                false,
            ),
            "http.bind_address",
        ),
        (
            import("[http]\nbind_address = \"x\"\n", None, None, false),
            "kind",
        ),
        (
            import("a = 1\n", Some("nobody"), None, false),
            "not a service",
        ),
        (json!({ "from": "elsewhere" }), "`document`"),
        (json!({ "from": "config_settings" }), "is gone"),
    ] {
        let res = app.admin(Method::POST, path, Some(body)).await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{}", res.text);
        assert!(res.text.contains(why), "{why}: {}", res.text);
    }

    // A secret, sealed, and the whole store exported: the secret left out
    // unless asked for, a reference always written.
    let secret = app
        .admin(
            Method::PUT,
            "/api/v1/system/settings",
            Some(json!({ "changes": [
                {"layer": "service", "service": "call-manager", "key": "http.api_token", "value": "s3cret-export"},
                {"layer": "platform", "key": "events.auth_token", "reference": "gcp-sm://projects/p/secrets/events"},
            ]})),
        )
        .await;
    assert_eq!(secret.status, StatusCode::OK, "{}", secret.text);
    let export = app
        .admin(Method::GET, "/api/v1/system/settings/export", None)
        .await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.text);
    assert!(!export.text.contains("s3cret-export"), "{}", export.text);
    assert!(
        export.text.contains("service call-manager:http.api_token"),
        "{}",
        export.text
    );
    assert!(
        export.text.contains("gcp-sm://projects/p/secrets/events"),
        "{}",
        export.text
    );
    assert!(
        export.text.contains("[node.call-manager.cm-2.http]"),
        "{}",
        export.text
    );
    let with = app
        .admin(
            Method::GET,
            "/api/v1/system/settings/export?secrets=include",
            None,
        )
        .await;
    assert!(with.text.contains("s3cret-export"), "{}", with.text);
    let audited = wait_for_audit(
        &app,
        "/api/v1/audit-log?action=GET%20/api/v1/system/settings/export",
        |e| e["detail"]["secrets"] == "include",
    )
    .await;
    assert!(!audited.to_string().contains("s3cret"), "{audited}");
    // Taken back into the store it came from: nothing to change.
    let back = app
        .admin(Method::POST, path, Some(json!({ "toml": with.text })))
        .await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.text);
    assert_eq!(back.json["source"], "export");
    assert_eq!(back.json["writes"], json!([]), "{}", back.text);
    assert!(back.json["change"].is_null());

    // /api/v1/config is gone (C10): the settings are edited here alone.
    for p in ["/api/v1/config", "/api/v1/config/call-manager/b2bua"] {
        let res = app.admin(Method::GET, p, None).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{p}: {}", res.text);
    }

    // A tenant's administrator reaches none of it.
    app.create_user_with_role("ta", "tenant_admin").await;
    let jwt = app.login("ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, p) in [
        (Method::GET, "/api/v1/system/settings/export"),
        (Method::GET, "/api/v1/system/settings/conflicts"),
    ] {
        let res = app.send_as(&jwt, method, p, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{p}: {}", res.text);
    }
    let res = app
        .send_as(
            &jwt,
            Method::POST,
            path,
            Some(import(cm3, Some("call-manager"), None, true)),
        )
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.text);
    app.finish().await;
}

/// Seed the admin's record of a node with its last beacon.
async fn seen_with(app: &App, id: &str, kind: &str, up: bool, last: Value) {
    sqlx::query(
        "INSERT INTO service_instances (site_id, id, kind, host, version, first_seen,
                                        last_seen, up, stopped, last)
         VALUES ('', $1, $2, 'h', '1', now(), now(), $3, false, $4)",
    )
    .bind(id)
    .bind(kind)
    .bind(up)
    .bind(last)
    .execute(app.storage.pool())
    .await
    .unwrap();
}

/// A stand-in for the admin's Redis: one node of a kind restarting at a
/// time.
#[derive(Default)]
struct HeldRestarts(std::sync::Mutex<Vec<(String, String)>>);

#[async_trait::async_trait]
impl fcp_api_core::v1::settings_delivery::SettingsHub for HeldRestarts {
    async fn publish_version(&self, _version: i64) -> Result<(), String> {
        Ok(())
    }

    async fn request_restart(
        &self,
        ask: &fcp_api_core::v1::settings_delivery::RestartAsk,
    ) -> Result<Result<(), String>, String> {
        let mut held = self.0.lock().unwrap();
        if let Some((_, node)) = held.iter().find(|(kind, _)| *kind == ask.kind) {
            return Ok(Err(node.clone()));
        }
        held.push((ask.kind.clone(), ask.node.clone()));
        Ok(Ok(()))
    }
}

/// A node's settings as its beacon says (C3b), and drain and restart: the
/// applied version, its source, behind or not, what waits for a restart,
/// drift, pins; a restart asked of a node that is up, one of a kind at a
/// time, audited; 404 for a node never seen, 409 for one that is down,
/// 503 without Redis.
#[tokio::test]
async fn a_node_shows_what_it_runs_on_and_is_asked_to_restart() {
    let mut app = require_app!();
    let record = |state: &str, version: i64, pending: Vec<&str>| {
        json!({
            "id": "x", "kind": "call_manager", "host": "h", "version": "1",
            "started_at": 1_700_000_000u64, "state": state, "beat_at": 1_700_000_100u64,
            "settings": {
                "version": version, "source": "admin", "pending_restart": pending,
                "drift": ["b2bua.max_calls"], "pins": ["http.api_token"], "imported": true,
            },
        })
    };
    // A change, so the store's version is ahead of a node on version 0.
    let saved = app
        .admin(
            Method::PUT,
            "/api/v1/system/settings",
            Some(json!({"changes": [{"layer": "platform", "key": "events.server_url", "value": "http://events:8081/ingest"}]})),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    let version = saved.json["change"]["id"].as_i64().unwrap();
    seen_with(
        &app,
        "cm-r1",
        "call_manager",
        true,
        record("serving", version, vec!["sip.tcp_bind"]),
    )
    .await;
    seen_with(
        &app,
        "cm-r2",
        "call_manager",
        true,
        record("serving", 0, vec![]),
    )
    .await;
    seen_with(
        &app,
        "cm-r3",
        "call_manager",
        false,
        record("stopping", version, vec![]),
    )
    .await;

    let node = app
        .admin(Method::GET, "/api/v1/system/settings/nodes/cm-r1", None)
        .await;
    assert_eq!(node.status, StatusCode::OK, "{}", node.text);
    assert_eq!(node.json["up"], true);
    assert_eq!(node.json["state"], "serving");
    assert_eq!(node.json["restarting"], false);
    let applied = &node.json["applied"];
    assert_eq!(applied["version"], version);
    assert_eq!(applied["source"], "admin");
    assert_eq!(applied["behind"], false);
    assert_eq!(applied["pending_restart"], json!(["sip.tcp_bind"]));
    assert_eq!(applied["drift"], json!(["b2bua.max_calls"]));
    assert_eq!(applied["pins"], json!(["http.api_token"]));
    assert_eq!(applied["imported"], true);
    let behind = app
        .admin(Method::GET, "/api/v1/system/settings/nodes/cm-r2", None)
        .await;
    assert_eq!(behind.json["applied"]["behind"], true, "{}", behind.text);
    // Kept after the node has gone.
    let gone = app
        .admin(Method::GET, "/api/v1/system/settings/nodes/cm-r3", None)
        .await;
    assert_eq!(gone.json["up"], false, "{}", gone.text);
    assert_eq!(gone.json["applied"]["version"], version);

    // Without Redis nothing can be asked.
    let restart = |id: &str| format!("/api/v1/system/settings/nodes/{id}/restart");
    let res = app.admin(Method::POST, &restart("cm-r1"), None).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE, "{}", res.text);

    app.router = create_router(
        app.state
            .clone()
            .with_settings_hub(std::sync::Arc::new(HeldRestarts::default())),
        &test_api_config(),
    );
    let res = app.admin(Method::POST, &restart("nobody"), None).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND, "{}", res.text);
    let res = app.admin(Method::POST, &restart("cm-r3"), None).await;
    assert_eq!(res.status, StatusCode::CONFLICT, "{}", res.text);
    let res = app.admin(Method::POST, &restart("cm-r1"), None).await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text);
    assert_eq!(res.json["status"], "requested");
    assert_eq!(res.json["kind"], "call_manager");
    assert_eq!(res.json["pending_restart"], json!(["sip.tcp_bind"]));
    // One of a kind at a time.
    let res = app.admin(Method::POST, &restart("cm-r2"), None).await;
    assert_eq!(res.status, StatusCode::CONFLICT, "{}", res.text);
    assert!(res.text.contains("cm-r1"), "{}", res.text);
    let audited = wait_for_audit(&app, "/api/v1/audit-log", |e| {
        e["detail"]["node"] == "cm-r1"
    })
    .await;
    assert_eq!(audited["status"], 202, "{audited}");
    assert_eq!(
        audited["detail"]["pending_restart"],
        json!(["sip.tcp_bind"])
    );

    // A tenant's administrator reaches none of it.
    app.create_user_with_role("ta2", "tenant_admin").await;
    let jwt = app.login("ta2", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    let res = app
        .send_as(&jwt, Method::POST, &restart("cm-r2"), None)
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.text);
    app.finish().await;
}

/// A store that a release before C8b wrote kept each name of a shared key
/// as its own platform row (§2.10): the admin's start folds each into its
/// one name, a disagreement listed at `GET /conflicts`.
#[tokio::test]
async fn shared_keys_written_under_each_name_are_folded_into_one() {
    use fcp_core::settings::{NewSettingsChange, SettingAddress, SettingValue, SettingWrite};
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let write = |key: &str, value: SettingValue| SettingWrite {
        address: SettingAddress::platform(key),
        value: Some(value),
    };
    store
        .save_settings_change(&NewSettingsChange {
            writes: vec![
                // The same address twice: one row.
                write(
                    "api.sso.public_url",
                    SettingValue::Value(json!("https://fcp.example")),
                ),
                write(
                    "api.provisioning.public_url",
                    SettingValue::Value(json!("https://fcp.example")),
                ),
                // Two different keys: one kept, one a conflict.
                write(
                    "api.session.signing_key",
                    SettingValue::Secret(json!("admin's")),
                ),
                write(
                    "auth.session_signing_key",
                    SettingValue::Secret(json!("events'")),
                ),
                // Only the events server's name: moved.
                write(
                    "auth.previous_session_signing_keys",
                    SettingValue::Secret(json!(["old"])),
                ),
            ],
            actor: "test".into(),
            request_id: None,
            reverts: None,
        })
        .await
        .unwrap();

    let folded = fcp_api_core::v1::settings_import::fold_shared_keys(store, "test")
        .await
        .unwrap()
        .expect("something folded");
    assert_eq!(folded.conflicts.len(), 1, "{folded:?}");
    // Once: nothing left to fold at the next start.
    assert!(
        fcp_api_core::v1::settings_import::fold_shared_keys(store, "test")
            .await
            .unwrap()
            .is_none()
    );

    let rows: std::collections::BTreeMap<String, Option<Value>> = store
        .list_settings(true)
        .await
        .unwrap()
        .into_iter()
        .filter(|s| s.address.layer == fcp_core::settings::Layer::Platform)
        .map(|s| (s.address.key.clone(), s.value.resolved()))
        .collect();
    for alias in [
        "api.provisioning.public_url",
        "auth.session_signing_key",
        "auth.previous_session_signing_keys",
    ] {
        assert!(!rows.contains_key(alias), "{alias} folded: {rows:?}");
    }
    assert_eq!(
        rows["api.sso.public_url"],
        Some(json!("https://fcp.example"))
    );
    assert_eq!(rows["api.session.signing_key"], Some(json!("admin's")));
    assert_eq!(
        rows["api.session.previous_signing_keys"],
        Some(json!(["old"]))
    );

    let open = app
        .admin(Method::GET, "/api/v1/system/settings/conflicts", None)
        .await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.text);
    let conflicts = open.json.as_array().unwrap();
    assert_eq!(conflicts.len(), 1, "{}", open.text);
    assert_eq!(
        conflicts[0]["key"], "api.session.signing_key",
        "{}",
        open.text
    );
    assert!(
        conflicts[0]["seen"][0]["source"]
            .as_str()
            .unwrap()
            .contains("auth.session_signing_key"),
        "{}",
        open.text
    );
    // A secret's values are never shown.
    assert!(!open.text.contains("events'"), "{}", open.text);
}

/// A node's `[[trunks]]` moved by its import (C9a): once, as platform
/// trunks for its kind under their file keys; a second kind's trunk of the
/// same name is the same trunk, used by both, its differences named; and
/// the platform's trunks are edited at `/system/trunks`.
#[tokio::test]
async fn a_nodes_trunks_move_to_the_table_once_and_are_edited_there() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let request = |service: &str, node: &str, trunks: Value| ImportRequest {
        node: node.into(),
        service: service.into(),
        toml: String::new(),
        content: [(
            if service == "sbc" {
                "core.trunks"
            } else {
                "trunks"
            }
            .to_string(),
            trunks,
        )]
        .into(),
    };

    let carrier = json!([{
        "name": "carrier",
        "hosts": ["10.0.0.1"],
        "direction": "Upstream",
    }]);
    let moved = move_node_content(
        &app.state,
        store,
        &request("call-manager", "cm-1", carrier.clone()),
    )
    .await
    .unwrap();
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert!(moved[0].contains("moved to the trunks table"), "{moved:?}");

    let listed = app.admin(Method::GET, "/api/v1/system/trunks", None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let data = listed.json.as_array().expect(&listed.text);
    assert_eq!(data.len(), 1, "{}", listed.text);
    assert_eq!(data[0]["id"], "platform:carrier");
    assert_eq!(data[0]["used_by"], json!(["call-manager"]));
    assert_eq!(data[0]["hosts"], json!(["10.0.0.1"]));
    // Not a tenant's: the tenant's list does not hold it.
    let tenants = app.admin(Method::GET, "/api/v1/trunks", None).await;
    assert!(
        !tenants.text.contains("platform:carrier"),
        "{}",
        tenants.text
    );

    // Once per node: its next import moves nothing, even changed.
    let again = move_node_content(
        &app.state,
        store,
        &request(
            "call-manager",
            "cm-1",
            json!([{"name": "carrier", "hosts": ["10.9.9.9"]}]),
        ),
    )
    .await
    .unwrap();
    assert!(again.is_empty(), "{again:?}");

    // Another kind's trunk of that name is the same carrier: it stands,
    // used by both, and the difference is named.
    let sbc = move_node_content(
        &app.state,
        store,
        &request(
            "sbc",
            "sbc-1",
            json!([{"name": "Carrier", "hosts": ["10.0.0.2"], "direction": "Upstream"}]),
        ),
    )
    .await
    .unwrap();
    assert!(sbc[0].contains("now used by sbc too"), "{sbc:?}");
    assert!(sbc[0].contains("hosts"), "{sbc:?}");
    let one = app
        .admin(Method::GET, "/api/v1/system/trunks/platform:carrier", None)
        .await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.text);
    assert_eq!(one.json["used_by"], json!(["call-manager", "sbc"]));
    assert_eq!(one.json["hosts"], json!(["10.0.0.1"]));

    // A node's trunk naming a tenant moves nothing.
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "ivr",
            "ivr-1",
            json!([{"name": "x", "hosts": ["10.0.0.3"], "tenant_id": app.tenant_a.to_string()}]),
        ),
    )
    .await;
    assert!(refused.is_err());

    // Edited, made and removed at /system/trunks.
    let edited = app
        .admin(
            Method::PATCH,
            "/api/v1/system/trunks/platform:carrier",
            Some(json!({"used_by": ["sbc", "call-manager", "sbc"], "hosts": ["10.0.0.5"]})),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.text);
    assert_eq!(edited.json["used_by"], json!(["call-manager", "sbc"]));
    let bad = app
        .admin(
            Method::PATCH,
            "/api/v1/system/trunks/platform:carrier",
            Some(json!({"used_by": ["registrar"]})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/trunks",
            Some(json!({"name": "second", "hosts": ["10.0.0.6"]})),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["id"], "platform:second");
    let clash = app
        .admin(
            Method::POST,
            "/api/v1/system/trunks",
            Some(json!({"name": "SECOND", "hosts": ["10.0.0.7"]})),
        )
        .await;
    assert_eq!(clash.status, StatusCode::CONFLICT, "{}", clash.text);
    // A tenant's trunk names no nodes.
    let tenants_own = app
        .admin(
            Method::POST,
            "/api/v1/trunks",
            Some(json!({"name": "own", "hosts": ["10.0.0.8"], "used_by": ["sbc"]})),
        )
        .await;
    assert_eq!(
        tenants_own.status,
        StatusCode::BAD_REQUEST,
        "{}",
        tenants_own.text
    );
    let gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/trunks/platform:second",
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
}

/// A call manager's `[queue.queues.*]` move to `queue_configs` once, in its
/// default tenant; a queue of that name there stands, and a number already
/// taken refuses the move (docs/CONFIGURATION_IN_DATABASE.md C9b).
#[tokio::test]
async fn a_nodes_queues_move_to_the_table_once_in_its_tenant() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let tenant = app.tenant_a.to_string();
    let request = |node: &str, queues: Value| ImportRequest {
        node: node.into(),
        service: "call-manager".into(),
        toml: String::new(),
        content: [
            ("queue.queues".to_string(), queues),
            ("service.default_tenant_id".to_string(), json!(tenant)),
        ]
        .into(),
    };

    // A queue whose number another queue of the tenant already answers
    // refuses the whole move: nothing is written, and the node may try
    // again.
    let other = app
        .admin_in(
            app.tenant_a,
            Method::POST,
            "/api/v1/queue-configs",
            Some(json!({"name": "existing", "extension": "7601"})),
        )
        .await;
    assert_eq!(other.status, StatusCode::CREATED, "{}", other.text);
    let clash = json!({
        "sales": {"extension": "7600", "name": "Sales Line", "agent_weights": {"1001": 5}},
        "billing": {"extension": "7601"},
    });
    let refused = move_node_content(&app.state, store, &request("cm-q", clash)).await;
    assert!(refused.is_err(), "{refused:?}");
    let none = app
        .admin_in(app.tenant_a, Method::GET, "/api/v1/queue-configs", None)
        .await;
    assert!(!none.text.contains("\"sales\""), "{}", none.text);

    // Two of the file's queues on one number are refused too.
    let twice = move_node_content(
        &app.state,
        store,
        &request(
            "cm-q",
            json!({"a": {"extension": "7610"}, "b": {"extension": "7610"}}),
        ),
    )
    .await;
    assert!(twice.is_err(), "{twice:?}");

    let file = json!({
        "sales": {
            "extension": "7600",
            "name": "Sales Line",
            "strategy": "weighted",
            "agent_weights": {"1001": 5},
            "schedule": [{"days": [0, 1], "start_time": "08:00", "end_time": "12:00"}],
            "closed_destination": "voicemail:7600",
        },
    });
    let moved = move_node_content(&app.state, store, &request("cm-q", file.clone()))
        .await
        .unwrap();
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert!(moved[0].contains("moved to queue_configs"), "{moved:?}");
    let listed = app
        .admin_in(app.tenant_a, Method::GET, "/api/v1/queue-configs", None)
        .await;
    let data = listed.json.as_array().expect(&listed.text);
    let q = data
        .iter()
        .find(|q| q["name"] == "sales")
        .expect(&listed.text);
    assert_eq!(q["tenant_id"], json!(tenant));
    assert_eq!(q["strategy"], "weighted");
    assert_eq!(q["options"]["display_name"], "Sales Line");
    assert_eq!(q["options"]["agent_weights"], json!({"1001": 5}));
    assert_eq!(q["options"]["hours"][0]["closes"], "12:00");
    assert_eq!(q["options"]["closed_destination"], "voicemail:7600");

    // Once per node.
    let again = move_node_content(&app.state, store, &request("cm-q", file.clone()))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");

    // Another call manager's queue of that name is the same queue: it
    // stands, and the difference is named.
    let mut other = file.clone();
    other["sales"]["strategy"] = json!("linear");
    let second = move_node_content(&app.state, store, &request("cm-q2", other))
        .await
        .unwrap();
    assert!(second[0].contains("it stands"), "{second:?}");
    assert!(second[0].contains("strategy"), "{second:?}");
    let one = app
        .admin_in(app.tenant_a, Method::GET, "/api/v1/queue-configs", None)
        .await;
    let n = one
        .json
        .as_array()
        .unwrap()
        .iter()
        .filter(|q| q["name"] == "sales")
        .count();
    assert_eq!(n, 1, "{}", one.text);
    app.finish().await;
}

/// A call manager's `[pbx.hunt_groups]` and `[pbx.pickup_groups]` move once
/// to their tables in its default tenant, or a hunt group's own tenant; a
/// group already there stands, and a taken number or a shared member
/// refuses the move (docs/CONFIGURATION_IN_DATABASE.md C9c).
#[tokio::test]
async fn a_nodes_hunt_and_pickup_groups_move_to_their_tables_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let tenant = app.tenant_a.to_string();
    let request = |node: &str, key: &str, groups: Value| ImportRequest {
        node: node.into(),
        service: "call-manager".into(),
        toml: String::new(),
        content: [
            (key.to_string(), groups),
            ("service.default_tenant_id".to_string(), json!(tenant)),
        ]
        .into(),
    };
    let list = |path: &'static str| {
        let app = &app;
        async move {
            app.admin_in(app.tenant_a, Method::GET, path, None)
                .await
                .json
                .as_array()
                .cloned()
                .unwrap_or_default()
        }
    };

    // A number a queue answers refuses the hunt groups' move whole.
    let queue = app
        .admin_in(
            app.tenant_a,
            Method::POST,
            "/api/v1/queue-configs",
            Some(json!({"name": "q-7801", "extension": "7801"})),
        )
        .await;
    assert_eq!(queue.status, StatusCode::CREATED, "{}", queue.text);
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "cm-g",
            "pbx.hunt_groups",
            json!({"7800": {"name": "Sales", "members": ["1001"]},
                   "7801": {"name": "Support", "members": ["1002"]}}),
        ),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(list("/api/v1/hunt-groups").await.is_empty());

    let hunt = json!({
        "7800": {"name": "Sales", "strategy": "sequential", "members": ["1001", "1002"],
                 "ring_timeout": 10, "no_answer_destination": "voicemail:7800"},
    });
    let moved = move_node_content(
        &app.state,
        store,
        &request("cm-g", "pbx.hunt_groups", hunt.clone()),
    )
    .await
    .unwrap();
    assert!(moved[0].contains("moved to hunt_groups"), "{moved:?}");
    let groups = list("/api/v1/hunt-groups").await;
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0]["extension"], "7800");
    assert_eq!(groups[0]["tenant_id"], json!(tenant));
    assert_eq!(groups[0]["strategy"], "sequential");
    assert_eq!(groups[0]["ring_timeout_secs"], 10);
    // Once per node.
    let again = move_node_content(
        &app.state,
        store,
        &request("cm-g", "pbx.hunt_groups", hunt.clone()),
    )
    .await
    .unwrap();
    assert!(again.is_empty(), "{again:?}");
    // Another node's copy stands, its difference named.
    let mut other = hunt.clone();
    other["7800"]["skip_busy"] = json!(true);
    let second = move_node_content(
        &app.state,
        store,
        &request("cm-g2", "pbx.hunt_groups", other),
    )
    .await
    .unwrap();
    assert!(second[0].contains("it stands"), "{second:?}");
    assert!(second[0].contains("skip_busy"), "{second:?}");

    // Pickup groups: two of the file's sharing a member are refused.
    let shared = move_node_content(
        &app.state,
        store,
        &request(
            "cm-g",
            "pbx.pickup_groups",
            json!({"a": {"members": ["1001"]}, "b": {"members": ["1001"]}}),
        ),
    )
    .await;
    assert!(shared.is_err(), "{shared:?}");
    let moved = move_node_content(
        &app.state,
        store,
        &request(
            "cm-g",
            "pbx.pickup_groups",
            json!({"floor1": {"members": ["1001", "1002"]}}),
        ),
    )
    .await
    .unwrap();
    assert!(moved[0].contains("moved to pickup_groups"), "{moved:?}");
    let pickups = list("/api/v1/pickup-groups").await;
    assert_eq!(pickups.len(), 1, "{pickups:?}");
    assert_eq!(pickups[0]["members"], json!(["1001", "1002"]));
    app.finish().await;
}

/// A call manager's `[pbx.cmc]` and `[pbx.fac]` move into its default
/// tenant's account code tables once per node (C9c2), all or none; a rule
/// the tenant has set stands.
#[tokio::test]
async fn a_nodes_account_codes_move_to_their_tables_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let tenant = app.tenant_a.to_string();
    let request = |node: &str, key: &str, value: Value| ImportRequest {
        node: node.into(),
        service: "call-manager".into(),
        toml: String::new(),
        content: [
            (key.to_string(), value),
            ("service.default_tenant_id".to_string(), json!(tenant)),
        ]
        .into(),
    };
    let codes = app
        .state
        .storage
        .as_ref()
        .unwrap()
        .account_code_store()
        .unwrap()
        .clone();

    // A code that is no code refuses the key's move whole.
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "cm-c",
            "pbx.fac",
            json!({"enabled": true, "required_for": ["011*"], "valid_codes": ["1234", "12x4"]}),
        ),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(codes
        .list_authorization_codes(&app.tenant_a)
        .await
        .unwrap()
        .is_empty());
    assert!(codes
        .get_account_code_policy(&app.tenant_a)
        .await
        .unwrap()
        .is_none());

    let fac = json!({"enabled": true, "required_for": ["011*"], "valid_codes": ["1234", "5678"]});
    let moved = move_node_content(&app.state, store, &request("cm-c", "pbx.fac", fac.clone()))
        .await
        .unwrap();
    assert!(
        moved.iter().any(|l| l.contains("the fac rule: moved")),
        "{moved:?}"
    );
    assert!(
        moved.iter().all(|l| !l.contains("1234")),
        "the digits are not reported: {moved:?}"
    );
    let stored = codes.list_authorization_codes(&app.tenant_a).await.unwrap();
    assert_eq!(
        stored
            .iter()
            .map(|c| (c.name.as_str(), c.code.as_str()))
            .collect::<Vec<_>>(),
        [("fac-1", "1234"), ("fac-2", "5678")]
    );
    // Once per node.
    let again = move_node_content(&app.state, store, &request("cm-c", "pbx.fac", fac.clone()))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");

    // The matter codes take their rule beside the fac rule moved first.
    let cmc = json!({"enabled": true, "required_for": ["_1NXXNXXXXXX"], "valid_codes": ["100200"]});
    let moved = move_node_content(&app.state, store, &request("cm-c", "pbx.cmc", cmc))
        .await
        .unwrap();
    assert!(
        moved.iter().any(|l| l.contains("the cmc rule: moved")),
        "{moved:?}"
    );
    let policy = codes
        .get_account_code_policy(&app.tenant_a)
        .await
        .unwrap()
        .unwrap();
    assert!(policy.fac.enabled && policy.cmc.enabled);
    assert_eq!(policy.cmc.digits, 6, "the file's default");
    assert_eq!(
        codes.list_client_matter_codes(&app.tenant_a).await.unwrap()[0].code,
        "100200"
    );

    // Another node's copy: its rule stands with its difference named, the
    // code it shares stands, and its new code is added under a free name.
    let other = json!({"enabled": true, "required_for": ["00*"], "valid_codes": ["5678", "9999"]});
    let second = move_node_content(&app.state, store, &request("cm-c2", "pbx.fac", other))
        .await
        .unwrap();
    assert!(
        second
            .iter()
            .any(|l| l.contains("the fac rule") && l.contains("required_for")),
        "{second:?}"
    );
    let stored = codes.list_authorization_codes(&app.tenant_a).await.unwrap();
    assert_eq!(stored.len(), 3, "{stored:?}");
    assert!(stored.iter().any(|c| c.name == "fac-3" && c.code == "9999"));
    app.finish().await;
}

/// The platform's header rules (C9d): kept, checked, named by trunks, and a
/// platform administrator's alone; a node's file rules move once.
#[tokio::test]
async fn header_rules_are_the_platforms_and_move_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let rule = |name: &str| {
        json!({"name": name, "direction": "Egress", "methods": ["invite"],
               "actions": [{"action_type": "Add", "header_name": "X-Mark", "value": name}]})
    };

    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/header-rules",
            Some(rule("mark")),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["methods"], json!(["INVITE"]));
    assert_eq!(made.json["priority"], 100);
    let path = format!(
        "/api/v1/system/header-rules/{}",
        made.json["id"].as_str().unwrap()
    );
    for (body, code) in [
        (rule("mark"), StatusCode::CONFLICT),
        (
            json!({"name": "bad", "conditions": [{"header_name": "From", "pattern": "("}],
                   "actions": [{"action_type": "Remove", "header_name": "Server"}]}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"name": "none", "actions": []}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let res = app
            .admin(
                Method::POST,
                "/api/v1/system/header-rules",
                Some(body.clone()),
            )
            .await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }

    // A trunk names it: listed beside it, kept from renaming and deletion.
    let trunk = app
        .admin(
            Method::POST,
            "/api/v1/system/trunks",
            Some(json!({"name": "hmr-carrier", "hosts": ["10.0.0.9"], "header_rules": "mark"})),
        )
        .await;
    assert_eq!(trunk.status, StatusCode::CREATED, "{}", trunk.text);
    let read = app.admin(Method::GET, &path, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert_eq!(read.json["trunks"], json!(["hmr-carrier"]), "{}", read.text);
    let renamed = app.admin(Method::PUT, &path, Some(rule("other"))).await;
    assert_eq!(renamed.status, StatusCode::CONFLICT, "{}", renamed.text);
    let kept = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"name": "mark", "priority": 7, "enabled": false,
                        "actions": [{"action_type": "Remove", "header_name": "Server"}]})),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text);
    assert_eq!(kept.json["priority"], 7);
    assert_eq!(kept.json["enabled"], false);
    assert_eq!(kept.json["direction"], "Both", "replaced whole");
    let held = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(held.status, StatusCode::CONFLICT, "{}", held.text);

    // A tenant's administrator reaches none of it.
    app.create_user_with_role("hmr-ta", "tenant_admin").await;
    let jwt = app.login("hmr-ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, p) in [
        (Method::GET, "/api/v1/system/header-rules".to_string()),
        (Method::GET, path.clone()),
        (Method::DELETE, path.clone()),
    ] {
        let res = app.send_as(&jwt, method, &p, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{p}: {}", res.text);
    }

    // A node's file: a rule failing its check refuses the move whole; then
    // the rules move once, one of an existing name standing.
    let request = |node: &str, rules: Value| ImportRequest {
        node: node.into(),
        service: "sbc".into(),
        toml: String::new(),
        content: [("core.header_manipulation.rules".to_string(), rules)].into(),
    };
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "sbc-h",
            json!([rule("from-file"), {"name": "broken", "actions": [
                {"action_type": "Modify", "header_name": "To", "pattern": "[", "value": "x"}]}]),
        ),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let file = json!([rule("from-file"), rule("mark")]);
    let moved = move_node_content(&app.state, store, &request("sbc-h", file.clone()))
        .await
        .unwrap();
    assert!(
        moved.iter().any(|l| l.contains("\"from-file\": moved")),
        "{moved:?}"
    );
    assert!(
        moved
            .iter()
            .any(|l| l.contains("\"mark\": one was there; it stands") && l.contains("enabled")),
        "{moved:?}"
    );
    let again = move_node_content(&app.state, store, &request("sbc-h", file))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");
    let listed = app
        .admin(Method::GET, "/api/v1/system/header-rules", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let names: Vec<&str> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["mark", "from-file"], "by priority: {}", listed.text);

    // Once no trunk names it, it goes.
    let gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/trunks/platform:hmr-carrier",
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let gone = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    app.finish().await;
}

/// The platform's SIPREC servers and rules (C9d3): kept, checked, a
/// platform administrator's alone; an SBC's file servers and rules move
/// once, all or none.
#[tokio::test]
async fn siprec_servers_and_rules_are_the_platforms_and_move_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let server = |name: &str, priority: u32| json!({"name": name, "uri": format!("sip:{name}@rec.example.com"), "priority": priority});
    let servers = "/api/v1/system/siprec/servers";
    let rules = "/api/v1/system/siprec/rules";

    // Servers: made, refused, read, replaced, deleted.
    let made = app
        .admin(Method::POST, servers, Some(server("rec-a", 5)))
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["enabled"], true);
    assert_eq!(made.json["required"], false, "fail open unless asked");
    assert_eq!(made.json["srtp"], "auto", "SRTP where it can be had");
    let server_path = format!("{servers}/{}", made.json["id"].as_str().unwrap());
    for (body, code) in [
        (server("rec-a", 1), StatusCode::CONFLICT),
        (
            json!({"name": "bad", "uri": "http://rec.example.com"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"name": " ", "uri": "sip:x@y"}),
            StatusCode::BAD_REQUEST,
        ),
        // Never plain needs a server reached over TLS.
        (
            json!({"name": "plain", "uri": "sip:x@y", "srtp": "required"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"name": "plain", "uri": "sip:x@y", "srtp": "sometimes"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let res = app.admin(Method::POST, servers, Some(body.clone())).await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }
    let read = app.admin(Method::GET, &server_path, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert_eq!(read.json["uri"], "sip:rec-a@rec.example.com");
    let changed = app
        .admin(
            Method::PUT,
            &server_path,
            Some(json!({"name": "rec-a", "uri": "sips:rec-a@rec.example.com", "enabled": false})),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["priority"], 1, "replaced whole");
    assert_eq!(changed.json["enabled"], false);
    let required = app
        .admin(
            Method::PUT,
            &server_path,
            Some(json!({
                "name": "rec-a",
                "uri": "sips:rec-a@rec.example.com",
                "required": true,
                "srtp": "required"
            })),
        )
        .await;
    assert_eq!(required.status, StatusCode::OK, "{}", required.text);
    assert_eq!(required.json["required"], true);
    assert_eq!(required.json["srtp"], "required");
    let changed = app
        .admin(
            Method::PUT,
            &server_path,
            Some(json!({"name": "rec-a", "uri": "sips:rec-a@rec.example.com", "enabled": false})),
        )
        .await;
    assert_eq!(changed.json["required"], false, "replaced whole");
    assert_eq!(changed.json["srtp"], "auto", "replaced whole");

    // Rules: made, refused, read, replaced; a server's id is no rule's.
    let made_rule = app
        .admin(
            Method::POST,
            rules,
            Some(json!({"name": "inbound", "direction": "inbound", "callee_pattern": "^sip:1"})),
        )
        .await;
    assert_eq!(made_rule.status, StatusCode::CREATED, "{}", made_rule.text);
    assert_eq!(made_rule.json["direction"], "inbound");
    let rule_path = format!("{rules}/{}", made_rule.json["id"].as_str().unwrap());
    for (body, code) in [
        (json!({"name": "inbound"}), StatusCode::CONFLICT),
        (
            json!({"name": "bad", "caller_pattern": "("}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"name": "bad", "direction": "sideways"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let res = app.admin(Method::POST, rules, Some(body.clone())).await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }
    let read = app.admin(Method::GET, &rule_path, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert_eq!(read.json["callee_pattern"], "^sip:1");
    let changed = app
        .admin(
            Method::PUT,
            &rule_path,
            Some(json!({"name": "inbound", "trunk_names": ["carrier"]})),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["direction"], Value::Null, "replaced whole");
    assert_eq!(changed.json["trunk_names"], json!(["carrier"]));
    let crossed = app
        .admin(
            Method::GET,
            &format!("{rules}/{}", made.json["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(crossed.status, StatusCode::NOT_FOUND, "{}", crossed.text);

    // A tenant's administrator reaches none of it.
    app.create_user_with_role("siprec-ta", "tenant_admin").await;
    let jwt = app.login("siprec-ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, p) in [
        (Method::GET, servers.to_string()),
        (Method::GET, rules.to_string()),
        (Method::DELETE, server_path.clone()),
    ] {
        let res = app.send_as(&jwt, method, &p, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{p}: {}", res.text);
    }

    // An SBC's file: one failing its check refuses that key's move whole;
    // then each moves once, one of an existing name standing.
    let request = |node: &str, key: &str, records: Value| ImportRequest {
        node: node.into(),
        service: "sbc".into(),
        toml: String::new(),
        content: [(key.to_string(), records)].into(),
    };
    let file_server = |name: &str| json!({"name": name, "uri": format!("sip:{name}@file.example.com"), "enabled": true, "priority": 3});
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "sbc-s",
            "core.siprec.rules",
            json!([{"name": "ok"}, {"name": "broken", "callee_pattern": "["}]),
        ),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let twice = move_node_content(
        &app.state,
        store,
        &request(
            "sbc-s",
            "core.siprec.servers",
            json!([file_server("dup"), file_server("dup")]),
        ),
    )
    .await;
    assert!(twice.is_err(), "{twice:?}");
    let file = json!([file_server("rec-file"), file_server("rec-a")]);
    let moved = move_node_content(
        &app.state,
        store,
        &request("sbc-s", "core.siprec.servers", file.clone()),
    )
    .await
    .unwrap();
    assert!(
        moved.iter().any(|l| l.contains("\"rec-file\": moved")),
        "{moved:?}"
    );
    assert!(
        moved
            .iter()
            .any(|l| l.contains("\"rec-a\": one was there; it stands") && l.contains("uri")),
        "{moved:?}"
    );
    let again = move_node_content(
        &app.state,
        store,
        &request("sbc-s", "core.siprec.servers", file),
    )
    .await
    .unwrap();
    assert!(again.is_empty(), "{again:?}");
    let moved = move_node_content(
        &app.state,
        store,
        &request(
            "sbc-s",
            "core.siprec.rules",
            json!([{"name": "outbound", "direction": "outbound"}]),
        ),
    )
    .await
    .unwrap();
    assert!(
        moved.iter().any(|l| l.contains("\"outbound\": moved")),
        "{moved:?}"
    );
    let listed = app.admin(Method::GET, servers, None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let names: Vec<&str> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["rec-a", "rec-file"], "by priority: {}", listed.text);
    let listed = app.admin(Method::GET, rules, None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(listed.json.as_array().unwrap().len(), 2, "{}", listed.text);

    let gone = app.admin(Method::DELETE, &server_path, None).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let gone = app.admin(Method::DELETE, &rule_path, None).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let gone = app.admin(Method::DELETE, &rule_path, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text);
    app.finish().await;
}

/// A tenant keeps its own recording servers (`docs/SIPREC.md` §2.3): its
/// own and no one else's, the platform's apart, a digest password written
/// and never read back, and a platform server offered only by the
/// platform.
#[tokio::test]
async fn a_tenant_keeps_its_own_recording_servers() {
    use fcp_core::storage::TrunkStore;
    let app = require_app!();
    let mine = "/api/v1/siprec/servers";
    let b = app.tenant_b.to_string();
    let as_b = [(AUTH_HEADER, BEARER), ("x-fcp-tenant-id", b.as_str())];

    let made = app
        .admin(
            Method::POST,
            mine,
            Some(json!({
                "name": "ours", "uri": "sip:rec@ours.example.com", "priority": 2,
                "username": "fcp", "password": "s3cret"
            })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["username"], "fcp");
    assert_eq!(made.json["has_password"], true);
    assert_eq!(made.json["offered"], false);
    assert!(!made.text.contains("s3cret"), "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    let path = format!("{mine}/{id}");

    // Refused: offered by a tenant, an account without a password, a name
    // the tenant has.
    for (body, code) in [
        (
            json!({"name": "o", "uri": "sip:x@y", "offered": true}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"name": "o", "uri": "sip:x@y", "username": "u"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"name": "ours", "uri": "sip:x@y"}),
            StatusCode::CONFLICT,
        ),
    ] {
        let res = app.admin(Method::POST, mine, Some(body.clone())).await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }

    // A PUT without the password keeps it; an empty one with the account
    // is refused; dropping the account drops it.
    let kept = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"name": "ours", "uri": "sips:rec@ours.example.com", "username": "fcp"})),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text);
    assert_eq!(kept.json["has_password"], true, "{}", kept.text);
    let stored = app.storage.get_siprec(&id).await.unwrap().unwrap();
    let fcp_core::siprec::SiprecEntry::Server(server) = &stored.entry else {
        panic!("a server")
    };
    assert_eq!(
        server.auth.as_ref().and_then(|a| a.password.as_deref()),
        Some("s3cret"),
        "the password opened from where it is sealed"
    );
    assert_eq!(stored.tenant_id, Some(app.tenant_a));
    let emptied = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"name": "ours", "uri": "sip:x@y", "username": "fcp", "password": ""})),
        )
        .await;
    assert_eq!(emptied.status, StatusCode::BAD_REQUEST, "{}", emptied.text);

    // Another tenant neither sees nor touches it, and may use the name.
    let theirs = app.send(Method::GET, &path, &as_b, None).await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND, "{}", theirs.text);
    let gone = app.send(Method::DELETE, &path, &as_b, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text);
    let listed = app.send(Method::GET, mine, &as_b, None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(
        listed.json.as_array().map(Vec::len),
        Some(0),
        "{}",
        listed.text
    );
    let same_name = app
        .send(
            Method::POST,
            mine,
            &as_b,
            Some(json!({"name": "ours", "uri": "sip:rec@b.example.com"})),
        )
        .await;
    assert_eq!(same_name.status, StatusCode::CREATED, "{}", same_name.text);

    // The platform's routes are the platform's: a tenant's server is not
    // there, and a platform server is offered when the platform says so.
    let platform = "/api/v1/system/siprec/servers";
    let not_there = app
        .admin(Method::GET, &format!("{platform}/{id}"), None)
        .await;
    assert_eq!(
        not_there.status,
        StatusCode::NOT_FOUND,
        "{}",
        not_there.text
    );
    let listed = app.admin(Method::GET, platform, None).await;
    assert!(!listed.text.contains(&id), "{}", listed.text);
    let offered = app
        .admin(
            Method::POST,
            platform,
            Some(json!({"name": "shared", "uri": "sip:rec@platform.example.com", "offered": true})),
        )
        .await;
    assert_eq!(offered.status, StatusCode::CREATED, "{}", offered.text);
    assert_eq!(offered.json["offered"], true);
    let listed = app.admin(Method::GET, mine, None).await;
    assert_eq!(
        listed.json.as_array().map(Vec::len),
        Some(1),
        "the tenant's list is its own: {}",
        listed.text
    );
    let all = app.storage.list_tenant_siprec(None).await.unwrap();
    assert_eq!(all.len(), 2, "both tenants'");

    // Deleted by its tenant.
    let deleted = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text);
    app.finish().await;
}

#[tokio::test]
async fn push_apps_are_the_platforms_their_keys_never_shown_and_move_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_core::storage::TrunkStore;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();

    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/push-apps",
            Some(
                json!({"provider": "apns", "team_id": "TEAM1", "key_id": "K1",
                        "topics": ["com.example.voip"], "secret": "p8-secret"}),
            ),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["has_secret"], true);
    assert!(!made.text.contains("p8-secret"), "{}", made.text);
    let path = format!(
        "/api/v1/system/push-apps/{}",
        made.json["id"].as_str().unwrap()
    );
    for (body, code) in [
        // The team has one.
        (
            json!({"provider": "apns", "team_id": "TEAM1", "key_id": "K2",
                   "topics": ["x.voip"], "secret": "k"}),
            StatusCode::CONFLICT,
        ),
        // The cloud's apps each have their key.
        (
            json!({"provider": "fcm", "project_id": "keyless"}),
            StatusCode::BAD_REQUEST,
        ),
        // A relay beside keyed apps is a site's and a cloud's at once.
        (
            json!({"provider": "relay", "url": "http://link/push", "secret": "t"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"provider": "apns", "team_id": "T2", "key_id": "K", "topics": [],
                   "secret": "k"}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let res = app
            .admin(Method::POST, "/api/v1/system/push-apps", Some(body.clone()))
            .await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }

    // A PUT without a secret keeps the key; the store opens it for nodes.
    let kept = app
        .admin(
            Method::PUT,
            &path,
            Some(
                json!({"provider": "apns", "team_id": "TEAM1", "key_id": "K9",
                        "topics": ["com.example.voip"], "sandbox": true}),
            ),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text);
    assert_eq!(kept.json["key_id"], "K9");
    assert_eq!(kept.json["has_secret"], true);
    let read = app.admin(Method::GET, &path, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert!(!read.text.contains("p8-secret"), "{}", read.text);
    let stored = app.storage.list_push_apps().await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].secret.as_deref(), Some("p8-secret"));
    let switched = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"provider": "fcm", "project_id": "p", "secret": "{}"})),
        )
        .await;
    assert_eq!(
        switched.status,
        StatusCode::BAD_REQUEST,
        "{}",
        switched.text
    );

    // A tenant's administrator reaches none of it.
    app.create_user_with_role("push-ta", "tenant_admin").await;
    let jwt = app.login("push-ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, p) in [
        (Method::GET, "/api/v1/system/push-apps".to_string()),
        (Method::GET, path.clone()),
        (Method::DELETE, path.clone()),
    ] {
        let res = app.send_as(&jwt, method, &p, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{p}: {}", res.text);
    }

    // A node's file: an app whose key file the node could not read refuses
    // the move whole; then they move once, the team there standing.
    let request = |node: &str, key: &str, apps: Value| ImportRequest {
        node: node.into(),
        service: "call-manager".into(),
        toml: String::new(),
        content: [(key.to_string(), apps)].into(),
    };
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "cm-push",
            "push.fcm",
            json!([{"project_id": "unread", "service_account_file": "/nowhere.json"}]),
        ),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let apns = json!([
        {"team_id": "TEAM1", "key_id": "K1", "key": "file-key", "topics": ["com.example.voip"]},
        {"team_id": "TEAM2", "key_id": "K2", "key": "file-key-2", "topics": ["com.other.voip"]}
    ]);
    let moved = move_node_content(
        &app.state,
        store,
        &request("cm-push", "push.apns", apns.clone()),
    )
    .await
    .unwrap();
    assert!(
        moved.iter().any(|l| l.contains("\"TEAM2\": moved")),
        "{moved:?}"
    );
    assert!(
        moved
            .iter()
            .any(|l| l.contains("\"TEAM1\": one was there; it stands")
                && l.contains("secret")
                && !l.contains("file-key")),
        "{moved:?}"
    );
    let again = move_node_content(&app.state, store, &request("cm-push", "push.apns", apns))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");
    let listed = app
        .admin(Method::GET, "/api/v1/system/push-apps", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(listed.json.as_array().unwrap().len(), 2, "{}", listed.text);
    assert!(!listed.text.contains("file-key"), "{}", listed.text);

    for app_row in listed.json.as_array().unwrap() {
        let p = format!(
            "/api/v1/system/push-apps/{}",
            app_row["id"].as_str().unwrap()
        );
        let gone = app.admin(Method::DELETE, &p, None).await;
        assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    }
    let gone = app.admin(Method::GET, &path, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text);
    app.finish().await;
}

#[tokio::test]
async fn speech_providers_are_platform_rows_their_keys_never_shown_and_move_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();

    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/speech/providers",
            Some(json!({"purpose": "tts", "name": "cloud",
                        "entry": {"type": "openai", "api_key": "sk-secret", "model": "tts-1"}})),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["type"], "openai");
    assert_eq!(made.json["secrets_set"], json!(["api_key"]));
    assert!(!made.text.contains("sk-secret"), "{}", made.text);
    let path = format!(
        "/api/v1/system/speech/providers/{}",
        made.json["id"].as_str().unwrap()
    );
    for (body, code) in [
        (
            json!({"purpose": "tts", "name": "cloud", "entry": {"type": "piper"}}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"purpose": "tts", "name": "x", "entry": {"type": "nope"}}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"purpose": "stt", "name": "dg", "entry": {"type": "deepgram"}}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let res = app
            .admin(
                Method::POST,
                "/api/v1/system/speech/providers",
                Some(body.clone()),
            )
            .await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }
    // The same name hears too: a name is unique within its purpose.
    let hears = app
        .admin(
            Method::POST,
            "/api/v1/system/speech/providers",
            Some(json!({"purpose": "stt", "name": "cloud",
                        "entry": {"type": "openai", "api_key": "sk-hear"}})),
        )
        .await;
    assert_eq!(hears.status, StatusCode::CREATED, "{}", hears.text);

    let kept = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"purpose": "tts", "name": "cloud",
                        "entry": {"type": "openai", "model": "tts-1-hd"}})),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text);
    assert_eq!(kept.json["entry"]["model"], "tts-1-hd");
    assert_eq!(kept.json["secrets_set"], json!(["api_key"]));
    let read = app.admin(Method::GET, &path, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert!(!read.text.contains("sk-secret"), "{}", read.text);
    let rows =
        fcp_core::speech::SpeechAccountStore::list_platform_speech_providers(app.storage.as_ref())
            .await
            .unwrap();
    let cloud = rows
        .iter()
        .find(|p| p.name == "cloud" && p.purpose == fcp_core::speech::SpeechPurpose::Tts)
        .unwrap();
    assert_eq!(cloud.entry["api_key"], "sk-secret");
    // Never a tenant's: no tenant's list shows them.
    let tenant_accounts = app
        .admin(Method::GET, "/api/v1/speech/accounts", None)
        .await;
    assert_eq!(
        tenant_accounts.status,
        StatusCode::OK,
        "{}",
        tenant_accounts.text
    );
    assert!(
        !tenant_accounts.text.contains("cloud"),
        "{}",
        tenant_accounts.text
    );

    app.create_user_with_role("speech-ta", "tenant_admin").await;
    let jwt = app.login("speech-ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, p) in [
        (Method::GET, "/api/v1/system/speech/providers".to_string()),
        (Method::GET, path.clone()),
        (Method::DELETE, path.clone()),
    ] {
        let res = app.send_as(&jwt, method, &p, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{p}: {}", res.text);
    }

    // The TTS server's file: an entry that does not read refuses the move
    // whole; then both groups move once, the name there standing.
    let request = |key: &str, records: Value| ImportRequest {
        node: "tts-1".into(),
        service: "tts".into(),
        toml: String::new(),
        content: [(key.to_string(), records)].into(),
    };
    let refused = move_node_content(
        &app.state,
        store,
        &request(
            "tts.providers",
            json!([{"name": "p", "type": "piper", "bogus": 1}]),
        ),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let tts = json!([
        {"name": "piper", "type": "piper", "voices_dir": "/opt/piper-voices"},
        {"name": "cloud", "type": "openai", "api_key": "file-key"}
    ]);
    let moved = move_node_content(&app.state, store, &request("tts.providers", tts.clone()))
        .await
        .unwrap();
    assert!(
        moved.iter().any(|l| l.contains("\"piper\": moved")),
        "{moved:?}"
    );
    assert!(
        moved
            .iter()
            .any(|l| l.contains("\"cloud\": one was there; it stands")
                && l.contains("secrets")
                && !l.contains("file-key")),
        "{moved:?}"
    );
    let stt = json!({"deepgram": {"type": "deepgram", "api_key": "dg-key"}});
    let moved = move_node_content(&app.state, store, &request("stt.providers", stt))
        .await
        .unwrap();
    assert!(
        moved
            .iter()
            .any(|l| l.contains("stt provider \"deepgram\": moved")),
        "{moved:?}"
    );
    let again = move_node_content(&app.state, store, &request("tts.providers", tts))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");
    let listed = app
        .admin(Method::GET, "/api/v1/system/speech/providers", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let names: Vec<String> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            format!(
                "{}:{}",
                p["purpose"].as_str().unwrap(),
                p["name"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        names,
        ["stt:cloud", "stt:deepgram", "tts:cloud", "tts:piper"],
        "{}",
        listed.text
    );
    assert!(!listed.text.contains("dg-key"), "{}", listed.text);

    for row in listed.json.as_array().unwrap() {
        let p = format!(
            "/api/v1/system/speech/providers/{}",
            row["id"].as_str().unwrap()
        );
        let gone = app.admin(Method::DELETE, &p, None).await;
        assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    }
    let gone = app.admin(Method::GET, &path, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text);
    app.finish().await;
}

/// The platform's webhooks (C9f1): kept with their secret sealed and never
/// shown, checked, a platform administrator's alone and not a tenant's; a
/// call manager's `[events] webhooks` move once, all or none.
#[tokio::test]
async fn platform_webhooks_are_the_platforms_and_move_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let hooks = "/api/v1/system/webhooks";

    let made = app
        .admin(
            Method::POST,
            hooks,
            Some(json!({"url": "https://ops.example.com/fcp", "events": ["Call", "queue"], "secret": "ops-secret"})),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["events"], json!(["call", "queue"]));
    assert_eq!(made.json["signed"], true);
    assert!(!made.text.contains("ops-secret"), "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    let path = format!("{hooks}/{id}");
    // Sealed at rest where encryption is on, and opened when read.
    let sealed = PostgresStorage::new(
        PostgresConfig::new(db_url(&app.admin_url, &app.db_name)).with_encryption(
            fcp_crypto::EncryptionSettings::local_from_base64(
                "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
            )
            .unwrap(),
        ),
    )
    .await
    .expect("open with a master key");
    let mut kept = fcp_core::platform_webhook::PlatformWebhook::new("https://sealed.example.com");
    kept.secret = Some("sealed-secret".into());
    sealed.put_platform_webhook(&kept).await.unwrap();
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT endpoint_json ->> 'secret' FROM webhook_endpoints WHERE id = $1 AND tenant_id IS NULL",
    )
    .bind(&kept.id)
    .fetch_one(app.storage.pool())
    .await
    .unwrap();
    assert!(
        raw.as_deref().is_some_and(|r| r.starts_with("enc:v1:")),
        "{raw:?}"
    );
    let opened = sealed
        .get_platform_webhook(&kept.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.secret.as_deref(), Some("sealed-secret"));
    assert!(sealed.delete_platform_webhook(&kept.id).await.unwrap());
    for (body, code) in [
        (
            json!({"url": "https://ops.example.com/fcp"}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"url": "ftp://ops.example.com/fcp"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"url": "https://x.example.com", "events": ["calls"]}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let res = app.admin(Method::POST, hooks, Some(body.clone())).await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }
    let read = app.admin(Method::GET, &path, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert_eq!(read.json["url"], "https://ops.example.com/fcp");
    // Replaced whole, the secret kept when left out, then removed.
    let changed = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"url": "https://ops.example.com/fcp", "enabled": false})),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["events"], json!([]), "replaced whole");
    assert_eq!(changed.json["enabled"], false);
    assert_eq!(changed.json["signed"], true, "the secret kept");
    let opened = app
        .storage
        .get_platform_webhook(&id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.secret.as_deref(), Some("ops-secret"));
    let unsigned = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"url": "https://ops.example.com/fcp", "secret": ""})),
        )
        .await;
    assert_eq!(unsigned.json["signed"], false, "{}", unsigned.text);

    // Not a tenant's: the tenant's webhooks neither list nor read it.
    let tenants = app.admin(Method::GET, "/api/v1/webhooks", None).await;
    assert!(!tenants.text.contains(&id), "{}", tenants.text);
    let crossed = app
        .admin(Method::GET, &format!("/api/v1/webhooks/{id}"), None)
        .await;
    assert_ne!(crossed.status, StatusCode::OK, "{}", crossed.text);
    // A tenant's administrator reaches none of it.
    app.create_user_with_role("pwh-ta", "tenant_admin").await;
    let jwt = app.login("pwh-ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, p) in [
        (Method::GET, hooks.to_string()),
        (Method::DELETE, path.clone()),
    ] {
        let res = app.send_as(&jwt, method, &p, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{p}: {}", res.text);
    }

    // A call manager's file: an unknown category or two to one URL refuse
    // the move whole; then it moves once, one to an existing URL standing.
    let request = |node: &str, records: Value| ImportRequest {
        node: node.into(),
        service: "call-manager".into(),
        toml: String::new(),
        content: [("events.webhooks".to_string(), records)].into(),
    };
    for bad in [
        json!([{"url": "http://a.example/x"}, {"url": "http://b.example/x", "event_types": ["nope"]}]),
        json!([{"url": "http://a.example/x"}, {"url": "http://a.example/x"}]),
    ] {
        let refused = move_node_content(&app.state, store, &request("cm-w", bad.clone())).await;
        assert!(refused.is_err(), "{bad}: {refused:?}");
    }
    let file = json!([
        {"url": "http://hooks.internal:9000/events", "event_types": ["call"], "secret": "file-secret"},
        {"url": "https://ops.example.com/fcp", "event_types": ["registration"]},
    ]);
    let moved = move_node_content(&app.state, store, &request("cm-w", file.clone()))
        .await
        .unwrap();
    assert!(
        moved
            .iter()
            .any(|l| l.contains("http://hooks.internal:9000/events: moved")),
        "{moved:?}"
    );
    assert!(
        moved.iter().any(
            |l| l.contains("https://ops.example.com/fcp: one was there; it stands")
                && l.contains("events")
        ),
        "{moved:?}"
    );
    assert!(
        !moved.iter().any(|l| l.contains("file-secret")),
        "{moved:?}"
    );
    let again = move_node_content(&app.state, store, &request("cm-w", file))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");
    let listed = app.admin(Method::GET, hooks, None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let urls: Vec<&str> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        urls,
        [
            "http://hooks.internal:9000/events",
            "https://ops.example.com/fcp"
        ],
        "{}",
        listed.text
    );
    let moved_hook = app
        .storage
        .list_platform_webhooks()
        .await
        .unwrap()
        .into_iter()
        .find(|w| w.url.starts_with("http://hooks.internal"))
        .unwrap();
    assert_eq!(moved_hook.secret.as_deref(), Some("file-secret"));
    assert_eq!(moved_hook.events, ["call"]);

    let gone = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let gone = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text);
    app.finish().await;
}

/// The platform's least-cost routes (C9f1): rows of `lcr_routes` with no
/// tenant, each on a platform trunk, a platform administrator's alone and
/// not a tenant's; an SBC's `[core.lcr] routes` move once, after its
/// trunks, all or none.
#[tokio::test]
async fn platform_lcr_routes_are_the_platforms_and_move_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let routes = "/api/v1/system/lcr-routes";
    let request = |node: &str, content: Vec<(&str, Value)>| ImportRequest {
        node: node.into(),
        service: "sbc".into(),
        toml: String::new(),
        content: content
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    };

    // Trunks and routes in one import: the trunks first.
    let moved = move_node_content(
        &app.state,
        store,
        &request(
            "sbc-l",
            vec![
                (
                    "core.trunks",
                    json!([
                        {"name": "carrier-a", "hosts": ["10.0.0.1"]},
                        {"name": "carrier-b", "hosts": ["10.0.0.2"]},
                    ]),
                ),
                (
                    "core.lcr.routes",
                    json!([
                        {"prefix": "+44", "trunk_name": "carrier-a", "cost_per_minute": 0.012},
                        {"prefix": "+44", "trunk_name": "carrier-b", "cost_per_minute": 0.02, "priority": 5},
                    ]),
                ),
            ],
        ),
    )
    .await
    .unwrap();
    assert!(
        moved
            .iter()
            .any(|l| l.contains("route +44 on platform:carrier-a: moved")),
        "{moved:?}"
    );
    let listed = app.admin(Method::GET, routes, None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let data = listed.json.as_array().unwrap();
    assert_eq!(data.len(), 2, "{}", listed.text);
    let a = data
        .iter()
        .find(|r| r["trunk_id"] == "platform:carrier-a")
        .unwrap();
    assert_eq!(a["cost_per_minute"], json!(0.012), "{}", listed.text);
    assert_eq!(a["priority"], 100);
    // Not a tenant's.
    let tenants = app.admin(Method::GET, "/api/v1/lcr-routes", None).await;
    assert!(
        !tenants.text.contains("platform:carrier"),
        "{}",
        tenants.text
    );
    let path = format!("{routes}/{}", a["id"].as_str().unwrap());
    let crossed = app
        .admin(
            Method::GET,
            &format!("/api/v1/lcr-routes/{}", a["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(crossed.status, StatusCode::NOT_FOUND, "{}", crossed.text);

    // The routes: made, refused, read, replaced, deleted.
    let made = app
        .admin(
            Method::POST,
            routes,
            Some(
                json!({"prefix": "+1", "trunk_id": "platform:carrier-b", "cost_per_minute": 0.004}),
            ),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["enabled"], true);
    for (body, code) in [
        (
            json!({"prefix": "+1", "trunk_id": "platform:carrier-b", "cost_per_minute": 1}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"prefix": "+1", "trunk_id": "platform:nowhere", "cost_per_minute": 1}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"prefix": "+1*", "trunk_id": "platform:carrier-a", "cost_per_minute": 1}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let res = app.admin(Method::POST, routes, Some(body.clone())).await;
        assert_eq!(res.status, code, "{body}: {}", res.text);
    }
    let read = app.admin(Method::GET, &path, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    let changed = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({"prefix": "+44", "trunk_id": "platform:carrier-a", "cost_per_minute": 0.01, "enabled": false})),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["enabled"], false);
    let filtered = app
        .admin(
            Method::GET,
            &format!("{routes}?trunk_id=platform:carrier-b"),
            None,
        )
        .await;
    assert_eq!(
        filtered.json.as_array().unwrap().len(),
        2,
        "{}",
        filtered.text
    );

    // A tenant's administrator reaches none of it.
    app.create_user_with_role("lcr-ta", "tenant_admin").await;
    let jwt = app.login("lcr-ta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    for (method, p) in [
        (Method::GET, routes.to_string()),
        (Method::DELETE, path.clone()),
    ] {
        let res = app.send_as(&jwt, method, &p, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{p}: {}", res.text);
    }

    // Another SBC: a route on no platform trunk, a prefix the table
    // refuses or two for one prefix and trunk refuse the move whole; then
    // it moves once, one already there standing with its difference named.
    for bad in [
        json!([{"prefix": "+33", "trunk_name": "nowhere", "cost_per_minute": 0.1}]),
        json!([{"prefix": "+33#", "trunk_name": "carrier-a", "cost_per_minute": 0.1}]),
        json!([
            {"prefix": "+33", "trunk_name": "carrier-a", "cost_per_minute": 0.1},
            {"prefix": "+33", "trunk_name": "carrier-a", "cost_per_minute": 0.2},
        ]),
    ] {
        let refused = move_node_content(
            &app.state,
            store,
            &request("sbc-m", vec![("core.lcr.routes", bad.clone())]),
        )
        .await;
        assert!(refused.is_err(), "{bad}: {refused:?}");
    }
    let file = json!([
        {"prefix": "+33", "trunk_name": "Carrier-A", "cost_per_minute": 0.1},
        {"prefix": "+44", "trunk_name": "carrier-b", "cost_per_minute": 0.03, "priority": 5},
    ]);
    let moved = move_node_content(
        &app.state,
        store,
        &request("sbc-m", vec![("core.lcr.routes", file.clone())]),
    )
    .await
    .unwrap();
    assert!(
        moved
            .iter()
            .any(|l| l.contains("route +33 on platform:carrier-a: moved")),
        "{moved:?}"
    );
    assert!(
        moved.iter().any(
            |l| l.contains("route +44 on platform:carrier-b: one was there")
                && l.contains("cost_per_minute")
                && !l.contains("priority")
        ),
        "{moved:?}"
    );
    let again = move_node_content(
        &app.state,
        store,
        &request("sbc-m", vec![("core.lcr.routes", file)]),
    )
    .await
    .unwrap();
    assert!(again.is_empty(), "{again:?}");

    let gone = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let gone = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text);
    app.finish().await;
}

/// The IVR's and voicemail server's DID routes (C9f2) become numbers'
/// destinations: each number made where there is none and bound to its flow
/// or its mailbox's owner, an untenanted flow given its number's tenant,
/// once and all or none, a number already bound standing with its
/// difference named; a name the mailbox answers by needs nothing.
#[tokio::test]
async fn did_routes_move_to_numbers_destinations_once() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_core::storage::{LineBindingStore, PhoneNumberStore};
    use fcp_core::BindingType;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let request = |service: &str, node: &str, content: Vec<(&str, Value)>| ImportRequest {
        node: node.into(),
        service: service.into(),
        toml: String::new(),
        content: content
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    };
    let bound = async |e164: &str| {
        let n = app
            .storage
            .get_phone_number_by_e164(e164)
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("{e164} made"));
        let b = app
            .storage
            .get_line_binding_by_phone_number(&n.id)
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("{e164} bound"));
        (n, b)
    };

    // The tenant's flow, a flow without a tenant, and a number of the
    // tenant's, not bound; another tenant's number.
    let made = app
        .admin(
            Method::POST,
            "/api/v1/flows",
            Some(hangup_flow("menu-a", "Menu")),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let mut loose = hangup_flow("loose", "Loose");
    loose["version"] = json!(1);
    let loose: fcp_flow::FlowDefinition = serde_json::from_value(loose).unwrap();
    assert!(loose.tenant_id.is_none());
    FlowStore::insert_flow(app.storage.as_ref(), loose)
        .await
        .unwrap();
    for (tenant, e164) in [
        (app.tenant_a, "+15185550401"),
        (app.tenant_b, "+15185550409"),
    ] {
        let res = app
            .admin_in(
                tenant,
                Method::POST,
                "/api/v1/phone-numbers",
                Some(json!({"e164": e164})),
            )
            .await;
        assert_eq!(res.status, StatusCode::CREATED, "{}", res.text);
    }
    let ivr = |node: &'static str, routes: Value| {
        request(
            "ivr",
            node,
            vec![
                ("flows.routes", routes),
                ("service.default_tenant_id", json!(app.tenant_b.to_string())),
            ],
        )
    };

    // Refused whole: no number, no flow, one number twice, a number of
    // another tenant than its flow's.
    for bad in [
        json!([{"did": "5000", "flow_id": "menu-a"}]),
        json!([{"did": "+15185550401", "flow_id": "nowhere"}]),
        json!([
            {"did": "+15185550402", "flow_id": "menu-a"},
            {"did": "15185550402", "flow_id": "menu-a"},
        ]),
        json!([
            {"did": "+15185550402", "flow_id": "menu-a"},
            {"did": "+15185550409", "flow_id": "menu-a"},
        ]),
    ] {
        let refused = move_node_content(&app.state, store, &ivr("ivr-x", bad.clone())).await;
        assert!(refused.is_err(), "{bad}: {refused:?}");
    }
    assert!(
        app.storage
            .get_phone_number_by_e164("+15185550402")
            .await
            .unwrap()
            .is_none(),
        "nothing written"
    );

    let file = json!([
        {"did": "+15185550401", "flow_id": "menu-a"},
        {"did": "15185550402", "flow_id": "menu-a"},
        {"did": "+15185550403", "flow_id": "loose"},
    ]);
    let moved = move_node_content(&app.state, store, &ivr("ivr-1", file.clone()))
        .await
        .unwrap();
    let (n, b) = bound("+15185550401").await;
    assert_eq!(b.binding_type, BindingType::Ivr, "{moved:?}");
    assert_eq!(b.flow_id.as_deref(), Some("menu-a"));
    assert_eq!(
        n.state,
        fcp_core::NumberState::Assigned,
        "it follows its binding"
    );
    let (n, b) = bound("+15185550402").await;
    assert_eq!((n.tenant_id, b.tenant_id), (app.tenant_a, app.tenant_a));
    assert_eq!(
        n.state,
        fcp_core::NumberState::Active,
        "made, routing calls"
    );
    // The untenanted flow given the node's default tenant with its number.
    let (n, b) = bound("+15185550403").await;
    assert_eq!(
        (n.tenant_id, b.flow_id.as_deref()),
        (app.tenant_b, Some("loose"))
    );
    let loose = FlowStore::get_flow(app.storage.as_ref(), "loose")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loose.tenant_id, Some(app.tenant_b.to_string()));
    assert!(
        moved
            .iter()
            .any(|l| l.contains("flow loose: had no tenant")),
        "{moved:?}"
    );
    // The tenant's lines list it; once moved, never again.
    let lines = app.admin(Method::GET, "/api/v1/line-bindings", None).await;
    assert!(lines.text.contains("menu-a"), "{}", lines.text);
    let again = move_node_content(&app.state, store, &ivr("ivr-1", file))
        .await
        .unwrap();
    assert!(again.is_empty(), "{again:?}");
    // Another IVR's route to a bound number: it stands, the difference named.
    let other = move_node_content(
        &app.state,
        store,
        &ivr(
            "ivr-2",
            json!([{"did": "+15185550401", "flow_id": "loose"}]),
        ),
    )
    .await;
    // `loose` is tenant B's now, the number tenant A's.
    assert!(other.is_err(), "{other:?}");
    let made = app
        .admin(
            Method::POST,
            "/api/v1/flows",
            Some(hangup_flow("menu-a2", "Menu 2")),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let other = move_node_content(
        &app.state,
        store,
        &ivr(
            "ivr-2",
            json!([{"did": "+15185550401", "flow_id": "menu-a2"}]),
        ),
    )
    .await
    .unwrap();
    assert!(
        other
            .iter()
            .any(|l| l.contains("+15185550401: bound already; it stands")
                && l.contains("flow menu-a2")),
        "{other:?}"
    );
    assert_eq!(
        bound("+15185550401").await.1.flow_id.as_deref(),
        Some("menu-a")
    );

    // The voicemail server's: a mailbox of a user; its extension needs
    // nothing, a number is made and bound to the owner.
    let user = app.create_user_with_role("vm-route", "end_user").await;
    let mailbox = app
        .admin(
            Method::POST,
            "/api/v1/voicemail/mailboxes",
            Some(json!({"tenant_id": app.tenant_a, "user_id": user, "pin": "4829"})),
        )
        .await;
    assert_eq!(mailbox.status, StatusCode::CREATED, "{}", mailbox.text);
    let mailbox_id = mailbox.json["id"].as_str().unwrap().to_string();
    let extension = mailbox.json["extension"].as_str().unwrap().to_string();
    let vm = |node: &'static str, routes: Value| {
        request("voicemail", node, vec![("voicemail.routes", routes)])
    };
    for bad in [
        json!([{"did": "+15185550501", "mailbox_id": "nowhere"}]),
        json!([{"did": "main-menu", "mailbox_id": mailbox_id}]),
        json!([{"did": "+15185550409", "mailbox_id": mailbox_id}]),
    ] {
        let refused = move_node_content(&app.state, store, &vm("vm-x", bad.clone())).await;
        assert!(refused.is_err(), "{bad}: {refused:?}");
    }
    let moved = move_node_content(
        &app.state,
        store,
        &vm(
            "vm-1",
            json!([
                {"did": extension, "mailbox_id": mailbox_id},
                {"did": "+15185550501", "mailbox_id": mailbox_id},
            ]),
        ),
    )
    .await
    .unwrap();
    assert!(
        moved
            .iter()
            .any(|l| l.contains(&format!("mailbox {mailbox_id} answers it already"))),
        "{moved:?}"
    );
    let (n, b) = bound("+15185550501").await;
    assert_eq!(b.binding_type, BindingType::Voicemail);
    assert_eq!(b.owner_user_id.map(|u| u.to_string()), Some(user));
    assert_eq!(n.tenant_id, app.tenant_a);
    app.finish().await;
}

/// The WebRTC gateway's `[e911]` lists (C9f2): held by the tenants'
/// emergency configurations, which it classifies by; the move writes
/// nothing, names who holds each entry, and refuses one none holds.
#[tokio::test]
async fn the_gateways_emergency_numbers_are_the_tenants() {
    use fcp_api_core::v1::content_import::move_node_content;
    use fcp_core::e911::EmergencyStore;
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let mut config = fcp_core::e911::EmergencyConfig::defaults(app.tenant_b);
    config.emergency_numbers = vec!["911".into(), "112".into()];
    config.dial_prefixes = vec!["0".into()];
    app.emergency.put_emergency_config(&config).await.unwrap();
    let lists = app.emergency.list_emergency_number_lists().await.unwrap();
    assert_eq!(lists.len(), 1, "{lists:?}");
    let all = fcp_core::e911::EmergencyNumberLists::of_every_tenant(lists.iter().map(|(_, l)| l));
    assert_eq!(all.emergency_numbers, ["911", "112"]);
    assert_eq!(all.dial_prefixes, ["9", "0"]);

    let request = |key: &str, v: Value| ImportRequest {
        node: "gw-1".into(),
        service: "webrtc-gateway".into(),
        toml: String::new(),
        content: [(key.to_string(), v)].into_iter().collect(),
    };
    let refused = move_node_content(
        &app.state,
        store,
        &request("e911.emergency_numbers", json!(["911", "000"])),
    )
    .await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| format!("{e:?}").contains("000")),
        "{refused:?}"
    );
    let moved = move_node_content(
        &app.state,
        store,
        &request("e911.emergency_numbers", json!(["911", "112"])),
    )
    .await
    .unwrap();
    assert!(
        moved
            .iter()
            .any(|l| l.starts_with("911: the platform's default")),
        "{moved:?}"
    );
    assert!(
        moved
            .iter()
            .any(|l| l.starts_with("112: held by") && l.contains(&app.tenant_b.to_string())),
        "{moved:?}"
    );
    let moved = move_node_content(
        &app.state,
        store,
        &request("e911.dial_prefixes", json!(["0"])),
    )
    .await
    .unwrap();
    assert_eq!(moved.len(), 1, "{moved:?}");
    let again = move_node_content(
        &app.state,
        store,
        &request("e911.emergency_numbers", json!(["911", "112"])),
    )
    .await
    .unwrap();
    assert!(again.is_empty(), "{again:?}");
    app.finish().await;
}

#[tokio::test]
async fn keys_promoted_after_a_nodes_import_are_taken_from_its_file_once() {
    use fcp_api_core::v1::settings_delivery::{delivery_for, import_node_file, import_promoted};
    use fcp_settings::delivery::ImportRequest;
    let app = require_app!();
    let store: &dyn SettingsStore = app.storage.as_ref();
    let request = |node: &str, toml: &str| ImportRequest {
        node: node.into(),
        service: "registrar".into(),
        toml: toml.into(),
        content: Default::default(),
    };
    let file = "[registrar]\nmax_expires = 7200\n";

    // A node that imported its file before the key was a store key: its
    // import was recorded and the key left out.
    let old = import_node_file(store, &request("reg-1", ""), None)
        .await
        .unwrap();
    assert!(!old.view.already_imported);
    let d = delivery_for(store, "reg-1", "registrar", None)
        .await
        .unwrap()
        .unwrap();
    assert!(d.imported);
    assert!(d.promoted.is_empty(), "{d:?}");
    assert!(d.config["registrar"].get("max_expires").is_none(), "{d:?}");

    // Its next import takes the promoted keys from its file, once.
    let taken = import_promoted(store, &request("reg-1", file), None)
        .await
        .unwrap();
    assert_eq!(taken.len(), 1);
    assert!(
        taken[0]
            .view
            .writes
            .iter()
            .any(|w| w.key == "registrar.max_expires"),
        "{:?}",
        taken[0].view.writes
    );
    let d = delivery_for(store, "reg-1", "registrar", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(d.promoted, vec!["0.25.810".to_string()]);
    assert_eq!(d.config["registrar"]["max_expires"], 7200);
    let again = import_promoted(
        store,
        &request("reg-1", "[registrar]\nmax_expires = 60\n"),
        None,
    )
    .await
    .unwrap();
    assert!(again[0].view.already_imported);
    assert!(again[0].view.writes.is_empty());

    // Another node of the kind with another value: the store's stands, and
    // the difference is a conflict for an administrator.
    import_node_file(store, &request("reg-2", ""), None)
        .await
        .unwrap();
    let other = import_promoted(
        store,
        &request("reg-2", "[registrar]\nmax_expires = 600\n"),
        None,
    )
    .await
    .unwrap();
    assert!(
        other[0].view.writes.is_empty(),
        "{:?}",
        other[0].view.writes
    );
    assert!(
        other[0]
            .view
            .conflicts
            .iter()
            .any(|c| c.key == "registrar.max_expires"),
        "{:?}",
        other[0].view.conflicts
    );
    let d = delivery_for(store, "reg-2", "registrar", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(d.promoted, vec!["0.25.810".to_string()]);
    assert_eq!(d.config["registrar"]["max_expires"], 7200);

    // A node importing for the first time takes them with its whole file,
    // and the release is then recorded with nothing left to write.
    import_node_file(store, &request("reg-3", file), None)
        .await
        .unwrap();
    let first = import_promoted(store, &request("reg-3", file), None)
        .await
        .unwrap();
    assert!(
        first[0].view.writes.is_empty(),
        "{:?}",
        first[0].view.writes
    );
    let d = delivery_for(store, "reg-3", "registrar", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(d.promoted, vec!["0.25.810".to_string()]);

    // A promoted key under `[service]` alone is a node's file, not an export.
    let media = |node: &str, toml: &str| ImportRequest {
        node: node.into(),
        service: "media".into(),
        toml: toml.into(),
        content: Default::default(),
    };
    import_node_file(store, &media("media-1", ""), None)
        .await
        .unwrap();
    let taken = import_promoted(
        store,
        &media("media-1", "[service]\nshutdown_timeout_secs = 12\n"),
        None,
    )
    .await
    .unwrap();
    assert!(
        taken[0]
            .view
            .writes
            .iter()
            .any(|w| w.key == "service.shutdown_timeout_secs"),
        "{:?}",
        taken[0].view
    );
    app.finish().await;
}

/// A call's SIPREC sessions are listed for its tenant, and for a platform
/// administrator across tenants (`docs/SIPREC.md` §4.5).
#[tokio::test]
async fn siprec_sessions_are_listed_by_tenant() {
    use fcp_core::siprec::{RecordingServer, SiprecSessionOutcome, SiprecSessionRecord};
    let app = require_app!();
    use fcp_core::recording::CallRecordingStore;
    let store =
        fcp_storage_postgres::recording::PostgresRecordingStore::new(app.storage.pool().clone());
    let server = RecordingServer {
        name: "rec".into(),
        uri: "sip:rec@srs.example".into(),
        enabled: true,
        priority: 1,
        required: false,
        srtp: Default::default(),
        offered: false,
        auth: None,
    };
    let mut ours = SiprecSessionRecord::new(app.tenant_a, "call-a", &server);
    ours.outcome = SiprecSessionOutcome::Failed;
    ours.reason = Some("the recording server refused: 503".into());
    ours.ended_at = Some(ours.started_at);
    let theirs = SiprecSessionRecord::new(app.tenant_b, "call-b", &server);
    store.create_siprec_session(&ours).await.unwrap();
    store.create_siprec_session(&theirs).await.unwrap();

    let a = app
        .admin(Method::GET, "/api/v1/siprec/sessions", None)
        .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.text);
    let rows = a.json.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{}", a.text);
    assert_eq!(rows[0]["id"], ours.id.as_str());
    assert_eq!(rows[0]["outcome"], "failed");
    assert_eq!(rows[0]["call_id"], "call-a");

    let b = app.tenant_b.to_string();
    let as_b = [(AUTH_HEADER, BEARER), ("x-fcp-tenant-id", b.as_str())];
    let theirs_listed = app
        .send(
            Method::GET,
            "/api/v1/siprec/sessions?outcome=recording",
            &as_b,
            None,
        )
        .await;
    assert_eq!(
        theirs_listed.status,
        StatusCode::OK,
        "{}",
        theirs_listed.text
    );
    let rows = theirs_listed.json.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], theirs.id.as_str());

    let bad = app
        .admin(Method::GET, "/api/v1/siprec/sessions?outcome=lost", None)
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    let all = app
        .admin(Method::GET, "/api/v1/system/siprec/sessions?limit=1", None)
        .await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.text);
    assert_eq!(all.json.as_array().unwrap().len(), 1);
    assert!(all.body["next_cursor"].is_string(), "{}", all.text);
    let one = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/siprec/sessions?tenant_id={}", app.tenant_b),
            None,
        )
        .await;
    assert_eq!(one.json.as_array().unwrap().len(), 1, "{}", one.text);
    assert_eq!(one.json[0]["id"], theirs.id.as_str());
}

/// Each recording server's list entry carries every node's last probe of
/// it, stale after three minutes; a test with no call manager to ask is
/// 503, and a tenant tests only its own (`docs/SIPREC.md` §4.5).
#[tokio::test]
async fn recording_servers_show_their_probes_and_are_tested_through_a_node() {
    use fcp_core::recording::CallRecordingStore;
    use fcp_core::siprec::SiprecServerProbe;
    use std::time::{Duration, SystemTime};
    let app = require_app!();
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/siprec/servers",
            Some(json!({"name": "rec", "uri": "sip:rec@probe.example"})),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    let store =
        fcp_storage_postgres::recording::PostgresRecordingStore::new(app.storage.pool().clone());
    let now = SystemTime::now();
    for (node, up, at) in [
        ("cm-1", true, now),
        ("cm-2", false, now - Duration::from_secs(600)),
    ] {
        store
            .put_siprec_probe(&SiprecServerProbe {
                node_id: node.into(),
                server_uri: "sip:rec@probe.example".into(),
                up,
                status: up.then_some(200),
                latency_ms: up.then_some(12),
                error: (!up).then(|| "no answer to OPTIONS".into()),
                checked_at: at,
                since: at,
            })
            .await
            .unwrap();
    }
    let list = app
        .admin(Method::GET, "/api/v1/system/siprec/servers", None)
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    let server = list
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id.as_str())
        .unwrap()
        .clone();
    let probes = server["probes"].as_array().unwrap();
    assert_eq!(probes.len(), 2, "{server}");
    assert_eq!(probes[0]["node_id"], "cm-1");
    assert_eq!(probes[0]["up"], true);
    assert_eq!(probes[0]["stale"], false);
    assert_eq!(probes[1]["stale"], true, "{server}");

    // The API here has no call manager to ask.
    let test = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/siprec/servers/{id}/test"),
            None,
        )
        .await;
    assert_eq!(
        test.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        test.text
    );
    // The platform's server is not the tenant's to test.
    let theirs = app
        .admin(
            Method::POST,
            &format!("/api/v1/siprec/servers/{id}/test"),
            None,
        )
        .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND, "{}", theirs.text);
}
