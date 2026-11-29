//! Numbers, extensions, lines and locations, route by route
//! (docs/DEEP_TESTING.md D3b): what each does, and what it must refuse.

use super::*;
use fcp_core::storage::PhoneNumberStore;
use fcp_core::PhoneNumberId;

impl App {
    async fn create_number(&self, tenant: TenantId, e164: &str, body: Value) -> String {
        let mut body = body;
        body["e164"] = json!(e164);
        let res = self
            .admin_in(tenant, Method::POST, "/api/v1/phone-numbers", Some(body))
            .await;
        assert_eq!(res.status, StatusCode::CREATED, "{}", res.text);
        res.json["id"].as_str().expect("number id").to_string()
    }

    async fn create_location(&self, tenant: TenantId, name: &str) -> String {
        let res = self
            .admin_in(
                tenant,
                Method::POST,
                "/api/v1/locations",
                Some(json!({
                    "name": name,
                    "address_line1": "1 State St",
                    "city": "Albany",
                    "state": "NY",
                    "postal_code": "12207",
                    "country": "US",
                })),
            )
            .await;
        assert_eq!(res.status, StatusCode::CREATED, "{}", res.text);
        res.json["id"].as_str().expect("location id").to_string()
    }
}

fn e911() -> Value {
    json!({
        "address1": "1 State St",
        "city": "Albany",
        "state": "NY",
        "postal_code": "12207",
        "country": "US",
    })
}

/// A number is activated once it has an emergency address, released back
/// to the pool bare, found there by another tenant, bought and deleted.
#[tokio::test]
async fn a_number_is_activated_released_bought_by_another_tenant_and_deleted() {
    let app = require_app!();
    let site = app.create_location(app.tenant_a, "HQ").await;
    let id = app
        .create_number(
            app.tenant_a,
            "+15185550101",
            json!({ "cnam": "ACME", "tags": ["sales"], "location_id": site }),
        )
        .await;
    let path = format!("/api/v1/phone-numbers/{id}");

    // Without an emergency address and callback a number cannot route calls.
    let early = app
        .admin(Method::POST, &format!("{path}/activate"), None)
        .await;
    assert_eq!(early.status, StatusCode::BAD_REQUEST, "{}", early.text);
    assert!(early.text.contains("E911"), "{}", early.text);
    let set = app
        .admin(
            Method::PATCH,
            &path,
            Some(
                json!({ "e911_address": e911(), "e911_callback": "+15185550101",
                         "block_list": ["+15185559999"], "recording_enabled": true }),
            ),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.text);
    let active = app
        .admin(Method::POST, &format!("{path}/activate"), None)
        .await;
    assert_eq!(active.status, StatusCode::OK, "{}", active.text);
    assert_eq!(active.json["state"], "active");
    assert!(active.json["activated_at"].is_string(), "{}", active.text);
    let again = app
        .admin(Method::POST, &format!("{path}/activate"), None)
        .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST, "{}", again.text);

    // A number answering a line is not given back while the line stands.
    let user = app.create_user("lena", None).await;
    let line = app
        .admin(
            Method::POST,
            "/api/v1/line-bindings",
            Some(json!({ "phone_number_id": id, "binding_type": "user", "owner_user_id": user })),
        )
        .await;
    assert_eq!(line.status, StatusCode::CREATED, "{}", line.text);
    let line_id = line.json["id"].as_str().unwrap().to_string();
    let bound = app
        .admin(Method::POST, &format!("{path}/release"), None)
        .await;
    assert_eq!(bound.status, StatusCode::CONFLICT, "{}", bound.text);
    let gone = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/line-bindings/{line_id}"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);

    // Tenant B cannot give back what is A's.
    let not_b = app
        .admin_in(app.tenant_b, Method::POST, &format!("{path}/release"), None)
        .await;
    assert_eq!(not_b.status, StatusCode::NOT_FOUND, "{}", not_b.text);

    let released = app
        .admin(Method::POST, &format!("{path}/release"), None)
        .await;
    assert_eq!(released.status, StatusCode::OK, "{}", released.text);
    let mine = app.admin(Method::GET, &path, None).await;
    assert_eq!(mine.status, StatusCode::NOT_FOUND, "{}", mine.text);

    // In the pool, found by area code and pattern, and nothing of A's on it.
    let found = app
        .admin_in(
            app.tenant_b,
            Method::GET,
            "/api/v1/phone-numbers/available?area_code=518&pattern=*0101",
            None,
        )
        .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.text);
    let pool = found.json.as_array().unwrap();
    assert_eq!(pool.len(), 1, "{}", found.text);
    let offered = &pool[0];
    assert_eq!(offered["id"], id.as_str());
    assert_eq!(offered["state"], "available");
    for (key, empty) in [
        ("e911_address", Value::Null),
        ("e911_callback", Value::Null),
        ("cnam", Value::Null),
        ("location_id", Value::Null),
        ("activated_at", Value::Null),
        ("tags", json!([])),
        ("recording_enabled", json!(false)),
    ] {
        assert_eq!(offered[key], empty, "{key} went to the pool: {offered}");
    }
    let elsewhere = app
        .admin_in(
            app.tenant_b,
            Method::GET,
            "/api/v1/phone-numbers/available?area_code=212",
            None,
        )
        .await;
    assert_eq!(elsewhere.json, json!([]), "{}", elsewhere.text);

    // B buys it; a second purchase finds it taken, an unknown id nothing.
    let bought = app
        .admin_in(
            app.tenant_b,
            Method::POST,
            &format!("{path}/purchase"),
            None,
        )
        .await;
    assert_eq!(bought.status, StatusCode::OK, "{}", bought.text);
    assert_eq!(bought.json["state"], "assigned");
    assert_eq!(bought.json["tenant_id"], app.tenant_b.to_string());
    assert_eq!(bought.json["block_anonymous"], false);
    let stored = app
        .storage
        .get_phone_number(&id.parse().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(stored.block_list.is_empty(), "{:?}", stored.block_list);
    let taken = app
        .admin(Method::POST, &format!("{path}/purchase"), None)
        .await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "{}", taken.text);
    let unknown = app
        .admin(
            Method::POST,
            &format!("/api/v1/phone-numbers/{}/purchase", PhoneNumberId::new()),
            None,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.text);

    // B deletes it; A cannot, and it is gone.
    let a_delete = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(a_delete.status, StatusCode::NOT_FOUND, "{}", a_delete.text);
    let deleted = app
        .admin_in(app.tenant_b, Method::DELETE, &path, None)
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text);
    let after = app.admin_in(app.tenant_b, Method::GET, &path, None).await;
    assert_eq!(after.status, StatusCode::NOT_FOUND, "{}", after.text);
    app.finish().await;
}

/// An extension is listed, read, changed and deleted by its number, and
/// dials only what is its tenant's.
#[tokio::test]
async fn an_extension_dials_only_its_tenants_things() {
    let app = require_app!();
    let alice = app.create_user("alice", None).await;
    let theirs = app
        .admin_in(
            app.tenant_b,
            Method::POST,
            "/api/v1/users",
            Some(json!({ "username": "mallory", "password": PASSWORD })),
        )
        .await;
    assert_eq!(theirs.status, StatusCode::CREATED, "{}", theirs.text);
    let mallory = theirs.json["id"].as_str().unwrap().to_string();
    let their_number = app
        .create_number(app.tenant_b, "+15185550202", json!({}))
        .await;
    let their_site = app.create_location(app.tenant_b, "B's HQ").await;
    let site = app.create_location(app.tenant_a, "HQ").await;

    // Another tenant's user, number or site is not a target.
    for body in [
        json!({ "number": "2001", "target": { "type": "user", "id": mallory } }),
        json!({ "number": "2001", "target": { "type": "phone_number", "id": their_number } }),
        json!({ "number": "2001", "target": { "type": "user", "id": alice },
                "location_id": their_site }),
    ] {
        let res = app
            .admin(Method::POST, "/api/v1/extensions", Some(body.clone()))
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{body}: {}", res.text);
    }

    let made = app
        .admin(
            Method::POST,
            "/api/v1/extensions",
            Some(
                json!({ "number": "2001", "target": { "type": "user", "id": alice },
                         "description": "front desk", "location_id": site }),
            ),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);

    let listed = app.admin(Method::GET, "/api/v1/extensions", None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let numbers: Vec<&str> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["number"].as_str().unwrap())
        .collect();
    assert!(numbers.contains(&"2001"), "{}", listed.text);
    let in_b = app
        .admin_in(app.tenant_b, Method::GET, "/api/v1/extensions", None)
        .await;
    assert_eq!(in_b.json, json!([]), "{}", in_b.text);

    let got = app
        .admin(Method::GET, "/api/v1/extensions/2001", None)
        .await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text);
    assert_eq!(got.json["target"], json!({ "type": "user", "id": alice }));
    assert_eq!(got.json["location_id"], site.as_str());
    let from_b = app
        .admin_in(app.tenant_b, Method::GET, "/api/v1/extensions/2001", None)
        .await;
    assert_eq!(from_b.status, StatusCode::NOT_FOUND, "{}", from_b.text);

    // Changed to point elsewhere: refused for another tenant's user, taken
    // for a number of its own, and its site cleared by an empty value.
    let to_b = app
        .admin(
            Method::PATCH,
            "/api/v1/extensions/2001",
            Some(json!({ "target": { "type": "user", "id": mallory } })),
        )
        .await;
    assert_eq!(to_b.status, StatusCode::BAD_REQUEST, "{}", to_b.text);
    let own_number = app
        .create_number(app.tenant_a, "+15185550203", json!({}))
        .await;
    let changed = app
        .admin(
            Method::PATCH,
            "/api/v1/extensions/2001",
            Some(
                json!({ "target": { "type": "phone_number", "id": own_number },
                         "location_id": "", "enabled": false }),
            ),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["target"]["type"], "phone_number");
    assert_eq!(changed.json["location_id"], Value::Null);
    assert_eq!(changed.json["enabled"], false);
    assert_eq!(changed.json["description"], "front desk");
    let missing = app
        .admin(
            Method::PATCH,
            "/api/v1/extensions/2999",
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.text);

    let b_delete = app
        .admin_in(
            app.tenant_b,
            Method::DELETE,
            "/api/v1/extensions/2001",
            None,
        )
        .await;
    assert_eq!(b_delete.status, StatusCode::NOT_FOUND, "{}", b_delete.text);
    let deleted = app
        .admin(Method::DELETE, "/api/v1/extensions/2001", None)
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text);
    let after = app
        .admin(Method::GET, "/api/v1/extensions/2001", None)
        .await;
    assert_eq!(after.status, StatusCode::NOT_FOUND, "{}", after.text);
    app.finish().await;
}

/// A line is listed and read in its tenant only, runs only its tenant's
/// flow, and is deleted.
#[tokio::test]
async fn a_line_is_its_tenants_and_runs_only_its_tenants_flow() {
    let app = require_app!();
    let flow = app
        .admin(
            Method::POST,
            "/api/v1/flows",
            Some(hangup_flow("menu-a", "Menu")),
        )
        .await;
    assert_eq!(flow.status, StatusCode::CREATED, "{}", flow.text);
    let their_flow = app
        .admin_in(
            app.tenant_b,
            Method::POST,
            "/api/v1/flows",
            Some(hangup_flow("menu-b", "Their menu")),
        )
        .await;
    assert_eq!(
        their_flow.status,
        StatusCode::CREATED,
        "{}",
        their_flow.text
    );
    let number = app
        .create_number(app.tenant_a, "+15185550301", json!({}))
        .await;

    let refused = app
        .admin(
            Method::POST,
            "/api/v1/line-bindings",
            Some(json!({ "phone_number_id": number, "binding_type": "ivr", "flow_id": "menu-b" })),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.text);
    let unknown = app
        .admin(
            Method::POST,
            "/api/v1/line-bindings",
            Some(json!({ "phone_number_id": number, "binding_type": "ivr", "flow_id": "nope" })),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{}", unknown.text);

    let made = app
        .admin(
            Method::POST,
            "/api/v1/line-bindings",
            Some(json!({ "phone_number_id": number, "binding_type": "ivr", "flow_id": "menu-a" })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    let path = format!("/api/v1/line-bindings/{id}");
    assert_eq!(made.json["flow_id"], "menu-a");

    let to_theirs = app
        .admin(Method::PATCH, &path, Some(json!({ "flow_id": "menu-b" })))
        .await;
    assert_eq!(
        to_theirs.status,
        StatusCode::BAD_REQUEST,
        "{}",
        to_theirs.text
    );
    let cleared = app
        .admin(Method::PATCH, &path, Some(json!({ "flow_id": "" })))
        .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.text);
    assert_eq!(cleared.json["flow_id"], Value::Null, "{}", cleared.text);

    let listed = app.admin(Method::GET, "/api/v1/line-bindings", None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let ids: Vec<&str> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![id.as_str()], "{}", listed.text);
    let in_b = app
        .admin_in(app.tenant_b, Method::GET, "/api/v1/line-bindings", None)
        .await;
    assert_eq!(in_b.json, json!([]), "{}", in_b.text);

    let got = app.admin(Method::GET, &path, None).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text);
    assert_eq!(got.json["phone_number_id"], number.as_str());
    let from_b = app.admin_in(app.tenant_b, Method::GET, &path, None).await;
    assert_eq!(from_b.status, StatusCode::NOT_FOUND, "{}", from_b.text);
    let b_delete = app
        .admin_in(app.tenant_b, Method::DELETE, &path, None)
        .await;
    assert_eq!(b_delete.status, StatusCode::NOT_FOUND, "{}", b_delete.text);

    let deleted = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text);
    let after = app.admin(Method::GET, &path, None).await;
    assert_eq!(after.status, StatusCode::NOT_FOUND, "{}", after.text);
    app.finish().await;
}

/// A site keeps its own emergency contacts (`docs/E911.md` "On-site
/// notification"): typed or as text, each checked, listening only for a
/// call contact, and whether the tenant's are told too.
#[tokio::test]
async fn a_site_keeps_its_own_emergency_contacts() {
    let app = require_app!();
    let site = app.create_location(app.tenant_a, "HQ").await;
    let path = format!("/api/v1/locations/{site}");

    let fresh = app.admin(Method::GET, &path, None).await;
    assert_eq!(
        fresh.json["emergency_contacts"],
        json!([]),
        "{}",
        fresh.text
    );
    assert_eq!(fresh.json["notify_tenant_contacts"], true);

    let saved = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({
                "emergency_contacts": [
                    { "kind": "call", "target": "2001", "name": "Security", "listen": true },
                    "frontdesk@example.com"
                ],
                "notify_tenant_contacts": false
            })),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert_eq!(saved.json["notify_tenant_contacts"], false);
    let contacts = &saved.json["emergency_contacts"];
    assert_eq!(contacts[0]["name"], "Security", "{}", saved.text);
    assert_eq!(contacts[0]["listen"], true);
    assert_eq!(contacts[1]["kind"], "email");
    assert_eq!(contacts[1]["listen"], false);
    let reread = app.admin(Method::GET, &path, None).await;
    assert_eq!(reread.json["emergency_contacts"], *contacts);

    // The readiness report lists the site's contacts under its name.
    let ready = app
        .admin(Method::GET, "/api/v1/emergency/readiness", None)
        .await;
    assert_eq!(ready.status, StatusCode::OK, "{}", ready.text);
    let listed = ready.json["notifications"]["contacts"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        listed
            .iter()
            .any(|c| c["site"] == "HQ" && c["target"] == "2001" && c["listen"] == true),
        "{}",
        ready.text
    );

    let not_a_call = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "emergency_contacts": [
                { "kind": "email", "target": "desk@example.com", "listen": true }
            ]})),
        )
        .await;
    assert_eq!(
        not_a_call.status,
        StatusCode::BAD_REQUEST,
        "{}",
        not_a_call.text
    );
    assert!(
        not_a_call.text.contains("only a call contact"),
        "{}",
        not_a_call.text
    );
    let unreadable = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "emergency_contacts": [{ "kind": "sms", "target": "12" }] })),
        )
        .await;
    assert_eq!(
        unreadable.status,
        StatusCode::BAD_REQUEST,
        "{}",
        unreadable.text
    );

    // A site that tells only its own, and has none, would tell nobody.
    let emptied = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "emergency_contacts": [] })),
        )
        .await;
    assert_eq!(emptied.status, StatusCode::OK, "{}", emptied.text);
    let ready = app
        .admin(Method::GET, "/api/v1/emergency/readiness", None)
        .await;
    assert!(
        ready.json["notifications"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i.as_str().unwrap().contains("emergency call from HQ")),
        "{}",
        ready.text
    );

    // Another tenant's site is not theirs to change.
    let from_b = app
        .admin_in(
            app.tenant_b,
            Method::PATCH,
            &path,
            Some(json!({ "emergency_contacts": [] })),
        )
        .await;
    assert_eq!(from_b.status, StatusCode::NOT_FOUND, "{}", from_b.text);
    app.finish().await;
}

/// A site is listed in its tenant, and is not deleted while anything is
/// placed there: each would be left at no address.
#[tokio::test]
async fn a_location_in_use_is_not_deleted() {
    let app = require_app!();
    let site = app.create_location(app.tenant_a, "HQ").await;
    let other = app.create_location(app.tenant_a, "Annex").await;
    let path = format!("/api/v1/locations/{site}");

    let listed = app.admin(Method::GET, "/api/v1/locations", None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let names: Vec<&str> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Annex", "HQ"], "{}", listed.text);
    let in_b = app
        .admin_in(app.tenant_b, Method::GET, "/api/v1/locations", None)
        .await;
    assert_eq!(in_b.json, json!([]), "{}", in_b.text);

    // Each kind of thing placed at the site holds it, until moved.
    let number = app
        .create_number(app.tenant_a, "+15185550401", json!({ "location_id": site }))
        .await;
    let refused = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(refused.text.contains("+15185550401"), "{}", refused.text);
    let moved = app
        .admin(
            Method::PATCH,
            &format!("/api/v1/phone-numbers/{number}"),
            Some(json!({ "location_id": other })),
        )
        .await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.text);

    let network = app
        .admin(
            Method::POST,
            "/api/v1/emergency/networks",
            Some(json!({ "cidr": "10.1.0.0/16", "location_id": site })),
        )
        .await;
    assert_eq!(network.status, StatusCode::CREATED, "{}", network.text);
    let refused = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(refused.text.contains("10.1.0.0/16"), "{}", refused.text);
    let network_id = network.json["id"].as_str().unwrap();
    let unmapped = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/emergency/networks/{network_id}"),
            None,
        )
        .await;
    assert_eq!(unmapped.status, StatusCode::NO_CONTENT, "{}", unmapped.text);

    let b_delete = app
        .admin_in(app.tenant_b, Method::DELETE, &path, None)
        .await;
    assert_eq!(b_delete.status, StatusCode::NOT_FOUND, "{}", b_delete.text);
    let deleted = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text);
    let after = app.admin(Method::GET, &path, None).await;
    assert_eq!(after.status, StatusCode::NOT_FOUND, "{}", after.text);
    app.finish().await;
}

/// `docs/LOCATION_DIAL_PLANS.md` L0: a number something in the tenant
/// already answers is refused (409), never replaced — an extension's, a
/// queue's, a meeting room's or a user's own — and another tenant's
/// numbers are not counted.
#[tokio::test]
async fn a_taken_number_is_refused_not_replaced() {
    let app = require_app!();
    let alice = app.create_user("alice", None).await;
    let bob = app.create_user("bob", None).await;
    let ext = |n: &str, who: &str| json!({ "number": n, "target": { "type": "user", "id": who } });

    let made = app
        .admin(
            Method::POST,
            "/api/v1/extensions",
            Some(ext("2101", &alice)),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    // The same number for Bob: refused, and Alice's kept.
    let again = app
        .admin(Method::POST, "/api/v1/extensions", Some(ext("2101", &bob)))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);
    assert!(
        again.text.contains("2101 is an extension"),
        "{}",
        again.text
    );
    let kept = app
        .admin(Method::GET, "/api/v1/extensions/2101", None)
        .await;
    assert_eq!(kept.json["target"]["id"], alice.as_str(), "{}", kept.text);

    // A queue's or a meeting room's number is not an extension's either way.
    let queue = app
        .admin(
            Method::POST,
            "/api/v1/queue-configs",
            Some(json!({ "name": "sales", "extension": "2101", "strategy": "longest_idle" })),
        )
        .await;
    assert_eq!(queue.status, StatusCode::CONFLICT, "{}", queue.text);
    let queue = app
        .admin(
            Method::POST,
            "/api/v1/queue-configs",
            Some(json!({ "name": "sales", "extension": "2700", "strategy": "longest_idle" })),
        )
        .await;
    assert_eq!(queue.status, StatusCode::CREATED, "{}", queue.text);
    let on_queue = app
        .admin(Method::POST, "/api/v1/extensions", Some(ext("2700", &bob)))
        .await;
    assert_eq!(on_queue.status, StatusCode::CONFLICT, "{}", on_queue.text);
    assert!(on_queue.text.contains("queue"), "{}", on_queue.text);
    let room = app
        .admin(
            Method::POST,
            "/api/v1/conferences/meetings",
            Some(json!({ "room_number": "2700", "name": "Room 2700" })),
        )
        .await;
    assert_eq!(room.status, StatusCode::CONFLICT, "{}", room.text);

    // A user's own extension field: the same rule, theirs excepted.
    let bob_takes = app
        .admin(
            Method::PUT,
            "/api/v1/users/bob",
            Some(json!({ "extension": "2700" })),
        )
        .await;
    assert_eq!(bob_takes.status, StatusCode::CONFLICT, "{}", bob_takes.text);

    // Another tenant may have every one of these numbers.
    let theirs = app
        .admin_in(
            app.tenant_b,
            Method::POST,
            "/api/v1/queue-configs",
            Some(json!({ "name": "sales", "extension": "2101", "strategy": "longest_idle" })),
        )
        .await;
    assert_eq!(theirs.status, StatusCode::CREATED, "{}", theirs.text);
}

/// `docs/LOCATION_DIAL_PLANS.md` L1: the tenant's and each location's dial
/// plan — an operator, a length, a site code, an outside prefix — checked
/// when saved, a new extension held to its location's length, and the
/// preview saying what a string reaches.
#[tokio::test]
async fn dial_plans_are_kept_checked_and_previewed() {
    let app = require_app!();
    let alice = app.create_user("alice", None).await;
    let hq = app.create_location(app.tenant_a, "HQ").await;
    let branch = app.create_location(app.tenant_a, "Branch").await;

    let got = app.admin(Method::GET, "/api/v1/dial-plan", None).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text);
    assert_eq!(got.json["tenant"]["numbering"], "tenant");
    assert_eq!(
        got.json["locations"].as_array().unwrap().len(),
        2,
        "{}",
        got.text
    );

    // The tenant's: an operator; numbering by location not yet.
    let put = app
        .admin(
            Method::PUT,
            "/api/v1/dial-plan",
            Some(json!({ "numbering": "tenant", "operator": "queue:reception" })),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    let not_yet = app
        .admin(
            Method::PUT,
            "/api/v1/dial-plan",
            Some(json!({ "numbering": "location" })),
        )
        .await;
    assert_eq!(not_yet.status, StatusCode::BAD_REQUEST, "{}", not_yet.text);

    // HQ: 3-digit extensions, its own operator, 9 for outside, site code 23.
    let hq_plan = app
        .admin(
            Method::PUT,
            &format!("/api/v1/locations/{hq}/dial-plan"),
            Some(json!({ "extension_length": 3, "operator": "ext:100",
                         "outside_prefix": "9", "site_code": "23" })),
        )
        .await;
    assert_eq!(hq_plan.status, StatusCode::OK, "{}", hq_plan.text);
    for (body, want) in [
        (json!({ "site_code": "2" }), StatusCode::CONFLICT),
        (json!({ "site_code": "234" }), StatusCode::CONFLICT),
        (json!({ "extension_length": 9 }), StatusCode::BAD_REQUEST),
        (json!({ "operator": "voicemail" }), StatusCode::BAD_REQUEST),
        (json!({ "outside_prefix": "0" }), StatusCode::BAD_REQUEST),
    ] {
        let res = app
            .admin(
                Method::PUT,
                &format!("/api/v1/locations/{branch}/dial-plan"),
                Some(body.clone()),
            )
            .await;
        assert_eq!(res.status, want, "{body}: {}", res.text);
    }

    // A new extension at HQ has its length.
    let ext = |n: &str, at: &str| json!({ "number": n, "target": { "type": "user", "id": alice }, "location_id": at });
    let long = app
        .admin(Method::POST, "/api/v1/extensions", Some(ext("1001", &hq)))
        .await;
    assert_eq!(long.status, StatusCode::BAD_REQUEST, "{}", long.text);
    let right = app
        .admin(Method::POST, "/api/v1/extensions", Some(ext("101", &hq)))
        .await;
    assert_eq!(right.status, StatusCode::CREATED, "{}", right.text);

    // The preview.
    let preview = |dial: &str, from: Option<&str>| {
        let mut path = format!("/api/v1/dial-plan/preview?dial={dial}");
        if let Some(from) = from {
            path.push_str(&format!("&from_location={from}"));
        }
        path
    };
    let at_hq = app.admin(Method::GET, &preview("0", Some(&hq)), None).await;
    assert_eq!(at_hq.json["reaches"], "operator", "{}", at_hq.text);
    assert_eq!(at_hq.json["target"], "ext:100");
    let at_branch = app
        .admin(Method::GET, &preview("0", Some(&branch)), None)
        .await;
    assert_eq!(
        at_branch.json["target"], "queue:reception",
        "{}",
        at_branch.text
    );
    let outside = app
        .admin(Method::GET, &preview("915125550100", Some(&hq)), None)
        .await;
    assert_eq!(outside.json["reaches"], "outside", "{}", outside.text);
    assert_eq!(outside.json["target"], "15125550100");
    let plain = app
        .admin(Method::GET, &preview("101", Some(&hq)), None)
        .await;
    assert_eq!(plain.json["reaches"], "unchanged", "{}", plain.text);
}

/// `docs/LOCATION_DIAL_PLANS.md` L2: switching to numbering by location
/// needs a site prefix and a site code everywhere; then two locations may
/// each have a 101 (a tenant-wide 101 or another at the same location may
/// not); the preview follows site codes; and the switch back is refused
/// while a number is at two locations.
#[tokio::test]
async fn numbering_by_location_lets_each_location_have_its_own_numbers() {
    let app = require_app!();
    let alice = app.create_user("alice", None).await;
    let hq = app.create_location(app.tenant_a, "HQ").await;
    let branch = app.create_location(app.tenant_a, "Branch").await;
    let put = |body: serde_json::Value| app.admin(Method::PUT, "/api/v1/dial-plan", Some(body));

    let no_prefix = put(json!({ "numbering": "location" })).await;
    assert_eq!(
        no_prefix.status,
        StatusCode::BAD_REQUEST,
        "{}",
        no_prefix.text
    );
    let no_codes = put(json!({ "numbering": "location", "site_prefix": "8" })).await;
    assert_eq!(no_codes.status, StatusCode::CONFLICT, "{}", no_codes.text);
    assert!(
        no_codes.text.contains("HQ") && no_codes.text.contains("Branch"),
        "{}",
        no_codes.text
    );
    for (at, code) in [(&hq, "23"), (&branch, "4")] {
        let res = app
            .admin(
                Method::PUT,
                &format!("/api/v1/locations/{at}/dial-plan"),
                Some(json!({ "site_code": code })),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    }
    let on = put(json!({ "numbering": "location", "site_prefix": "8" })).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text);
    let cleared = app
        .admin(
            Method::PUT,
            &format!("/api/v1/locations/{hq}/dial-plan"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        cleared.status,
        StatusCode::BAD_REQUEST,
        "a site code stays: {}",
        cleared.text
    );

    let ext = |n: &str, at: Option<&str>| {
        let mut body = json!({ "number": n, "target": { "type": "user", "id": alice } });
        if let Some(at) = at {
            body["location_id"] = json!(at);
        }
        body
    };
    let make = |body: serde_json::Value| app.admin(Method::POST, "/api/v1/extensions", Some(body));
    assert_eq!(
        make(ext("101", Some(&hq))).await.status,
        StatusCode::CREATED
    );
    assert_eq!(
        make(ext("101", Some(&branch))).await.status,
        StatusCode::CREATED
    );
    for (body, why) in [
        (ext("101", Some(&hq)), "another 101 at HQ"),
        (ext("101", None), "a tenant-wide 101"),
        (ext("812", Some(&hq)), "the site prefix"),
    ] {
        let res = make(body).await;
        assert_eq!(res.status, StatusCode::CONFLICT, "{why}: {}", res.text);
    }

    let app = &app;
    let preview = |dial: &str, from: &str| {
        let path = format!("/api/v1/dial-plan/preview?dial={dial}&from_location={from}");
        async move { app.admin(Method::GET, &path, None).await }
    };
    let here = preview("101", &hq).await;
    assert_eq!(here.json["reaches"], "extension", "{}", here.text);
    assert!(
        here.json["why"].as_str().unwrap().contains("HQ"),
        "{}",
        here.text
    );
    let there = preview("84101", &hq).await;
    assert_eq!(there.json["reaches"], "extension", "{}", there.text);
    assert!(
        there.json["why"].as_str().unwrap().contains("Branch"),
        "{}",
        there.text
    );
    let none = preview("84999", &hq).await;
    assert_eq!(none.json["reaches"], "nothing", "{}", none.text);

    let back = put(json!({ "numbering": "tenant" })).await;
    assert_eq!(back.status, StatusCode::CONFLICT, "{}", back.text);
    assert!(back.text.contains("101"), "{}", back.text);
}

/// `docs/LOCATION_DIAL_PLANS.md` L3: numbering by location, a user's own
/// extension is theirs at their location, so two users at two locations
/// each have 101; a route by number names its location (409 without when
/// two have it); a user moved onto a location whose 101 is taken is
/// refused; and the directory gives what to dial from where the reader is.
#[tokio::test]
async fn a_users_own_extension_is_theirs_at_their_location() {
    let app = require_app!();
    let hq = app.create_location(app.tenant_a, "HQ").await;
    let branch = app.create_location(app.tenant_a, "Branch").await;
    for (at, code) in [(&hq, "23"), (&branch, "4")] {
        let res = app
            .admin(
                Method::PUT,
                &format!("/api/v1/locations/{at}/dial-plan"),
                Some(json!({ "site_code": code })),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    }
    let on = app
        .admin(
            Method::PUT,
            "/api/v1/dial-plan",
            Some(json!({ "numbering": "location", "site_prefix": "8" })),
        )
        .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text);

    let make = |name: &'static str, at: &str| {
        let body = json!({
            "username": name,
            "password": PASSWORD,
            "role": "end_user",
            "extension": "101",
            "location_id": at,
        });
        let app = &app;
        async move { app.admin(Method::POST, "/api/v1/users", Some(body)).await }
    };
    let ann = make("l3-ann", &hq).await;
    assert_eq!(ann.status, StatusCode::CREATED, "{}", ann.text);
    let ben = make("l3-ben", &branch).await;
    assert_eq!(ben.status, StatusCode::CREATED, "{}", ben.text);
    let ann_id = ann.json["id"].as_str().unwrap().to_string();
    let ben_id = ben.json["id"].as_str().unwrap().to_string();
    let again = make("l3-cid", &hq).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);

    let both = app.admin(Method::GET, "/api/v1/extensions/101", None).await;
    assert_eq!(both.status, StatusCode::CONFLICT, "{}", both.text);
    for (at, who) in [(&hq, &ann_id), (&branch, &ben_id)] {
        let one = app
            .admin(
                Method::GET,
                &format!("/api/v1/extensions/101?location_id={at}"),
                None,
            )
            .await;
        assert_eq!(one.status, StatusCode::OK, "{}", one.text);
        assert_eq!(one.json["location_id"], json!(at), "{}", one.text);
        assert_eq!(one.json["target"]["id"], json!(who), "{}", one.text);
    }

    let moved = app
        .admin(
            Method::PUT,
            &format!("/api/v1/users/{}", "l3-ben"),
            Some(json!({ "location_id": hq })),
        )
        .await;
    assert_eq!(moved.status, StatusCode::CONFLICT, "{}", moved.text);

    let login = app.login("l3-ann", PASSWORD).await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.text);
    let token = login.json["token"].as_str().unwrap().to_string();
    let dir = app
        .send_as(&token, Method::GET, "/api/v1/me/directory", None)
        .await;
    assert_eq!(dir.status, StatusCode::OK, "{}", dir.text);
    let entry = |name: &str| -> Value {
        dir.json
            .as_array()
            .or_else(|| dir.json["data"].as_array())
            .unwrap_or_else(|| panic!("not a list: {}", dir.text))
            .iter()
            .find(|e| e["username"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} not listed: {}", dir.text))
    };
    assert_eq!(entry("l3-ann")["dial"], "101", "{}", dir.text);
    assert_eq!(entry("l3-ben")["dial"], "84101", "{}", dir.text);
    assert_eq!(entry("l3-ben")["location"], "Branch", "{}", dir.text);
}
