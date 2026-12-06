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
    assert_eq!(bind["apply"], "restart");
    assert_eq!(bind["layers"], json!(["service", "node"]));
    assert!(
        keys.iter().all(|k| k["key"] != "events.webhooks"),
        "content"
    );
    let all = app
        .admin(Method::GET, "/api/v1/system/settings/schema", None)
        .await;
    assert!(all.json["services"].as_array().unwrap().len() >= 16);

    // Refused, each with why: bootstrap, never read, content, an unknown
    // key, a platform key per kind, a value of the wrong type.
    for (change, why) in [
        (
            json!({"layer": "service", "service": "sbc", "key": "redis_url", "value": "redis://x"}),
            "bootstrap",
        ),
        (
            json!({"layer": "service", "service": "call-manager", "key": "events.redis_channel", "value": "x"}),
            "never read",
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

    // With the token, as a secret, and the platform's events server: valid,
    // and a restart for the node whose listener it is.
    let change = json!({ "changes": [
        public_bind,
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
        json!([{"node": "cm-2", "kind": "call-manager", "keys": ["http.bind_address"]}])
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
    assert_eq!(saved.json["change"]["entries"].as_array().unwrap().len(), 4);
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
                {"layer": "service", "service": "call-manager", "key": "http.bind_address", "value": "127.0.0.1:9084"}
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
            "/api/v1/system/settings/service/call-manager/http.bind_address",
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
