//! SNMP destinations (docs/SNMP.md §3, N2a): kept with their secrets
//! sealed and never returned, checked, a test trap sent from the admin to
//! a manager as a trap and as an inform, the catalog and the MIB, and none
//! of it for anyone but a platform administrator.

use super::*;
use fcp_core::snmp::SnmpStore;
use fcp_snmp::{AuthProtocol, PrivProtocol, UsmUser};
use fcp_testkit::snmp::StandInManager;

fn v3_destination(manager: &StandInManager, name: &str) -> serde_json::Value {
    json!({
        "name": name,
        "host": "127.0.0.1",
        "port": manager.addr().port(),
        "version": "v3",
        "user": {
            "name": "noc",
            "auth": "sha256",
            "auth_password": "auth-secret-1",
            "privacy": "aes128",
            "privacy_password": "priv-secret-1"
        },
        "notify": "inform",
        "timeout_ms": 500,
        "retries": 1,
        "filter": { "min_severity": "minor", "include": ["call.*", "fcpNodeStarted"] }
    })
}

#[tokio::test]
async fn snmp_destinations_are_kept_tested_and_never_shown_their_secrets() {
    let app = require_app!();
    let user = UsmUser::new(
        "noc",
        AuthProtocol::Sha256,
        "auth-secret-1",
        Some((PrivProtocol::Aes128, "priv-secret-1")),
    )
    .unwrap();
    let manager = StandInManager::start(&["public-noc"], vec![user]).await;

    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/snmp/destinations",
            Some(v3_destination(&manager, "NOC")),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    assert_eq!(made.json["user"]["name"], "noc");
    assert_eq!(made.json["port"], manager.addr().port());
    assert!(!made.text.contains("secret"), "{}", made.text);
    let kept = app
        .storage
        .get_snmp_destination(&id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        kept.destination.user.unwrap().privacy_password,
        "priv-secret-1"
    );

    // A second destination of the same name is refused; nonsense too.
    let again = app
        .admin(
            Method::POST,
            "/api/v1/system/snmp/destinations",
            Some(v3_destination(&manager, "noc")),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);
    for bad in [
        json!({ "name": "x", "host": "h", "version": "v2c" }),
        json!({ "name": "x", "host": "h", "version": "v3",
                "user": { "name": "u", "auth_password": "short" } }),
        json!({ "name": "x", "host": "h", "version": "v2c", "community": "c",
                "filter": { "include": ["nothing.here"] } }),
        json!({ "name": "x", "host": "h", "version": "v2c", "community": "c",
                "filter": { "min_severity": "loud" } }),
    ] {
        let res = app
            .admin(
                Method::POST,
                "/api/v1/system/snmp/destinations",
                Some(bad.clone()),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{bad}: {}", res.text);
    }

    // The test inform reaches the manager from the admin's engine, which
    // answers it.
    let test = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/snmp/destinations/{id}/test"),
            None,
        )
        .await;
    assert_eq!(test.status, StatusCode::OK, "{}", test.text);
    assert_eq!(test.json["sent"], true, "{}", test.text);
    assert_eq!(test.json["acknowledged"], true, "{}", test.text);
    assert_eq!(
        test.json["engine_id"],
        hex::encode(fcp_snmp::engine_id_text("api-test-admin"))
    );
    let taken = manager
        .expect(Duration::from_secs(5), |t| {
            t.trap_oid() == Some(fcp_snmp::test_trap_oid().as_slice())
        })
        .await
        .expect("the test inform");
    assert!(taken.encrypted && taken.authenticated);
    let node = fcp_snmp::catalog::object_oid("fcpNodeId").unwrap();
    assert_eq!(taken.text(&node), Some("api-test-admin"));

    // Changed to v2c without its community: refused; with it, a trap.
    let mut v2c = v3_destination(&manager, "NOC");
    v2c["version"] = json!("v2c");
    v2c["notify"] = json!("trap");
    v2c.as_object_mut().unwrap().remove("user");
    let res = app
        .admin(
            Method::PUT,
            &format!("/api/v1/system/snmp/destinations/{id}"),
            Some(v2c.clone()),
        )
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST, "{}", res.text);
    v2c["community"] = json!("public-noc");
    let res = app
        .admin(
            Method::PUT,
            &format!("/api/v1/system/snmp/destinations/{id}"),
            Some(v2c.clone()),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    assert_eq!(res.json["has_community"], true);
    assert!(res.json["user"].is_null());
    assert!(!res.text.contains("public-noc"), "{}", res.text);
    // Saved again without the community: it is kept.
    v2c.as_object_mut().unwrap().remove("community");
    v2c["port"] = json!(manager.addr().port());
    let res = app
        .admin(
            Method::PUT,
            &format!("/api/v1/system/snmp/destinations/{id}"),
            Some(v2c),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    let test = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/snmp/destinations/{id}/test"),
            None,
        )
        .await;
    assert_eq!(test.json["sent"], true, "{}", test.text);
    assert_eq!(test.json["acknowledged"], false, "{}", test.text);
    manager
        .expect(Duration::from_secs(5), |t| t.version == "v2c")
        .await
        .expect("the test trap over v2c");

    // An inform nobody answers is reported, not an error.
    manager.set_silent(true);
    let mut silent = v3_destination(&manager, "Silent");
    silent["retries"] = json!(0);
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/snmp/destinations",
            Some(silent),
        )
        .await;
    let silent_id = made.json["id"].as_str().unwrap().to_string();
    let test = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/snmp/destinations/{silent_id}/test"),
            None,
        )
        .await;
    assert_eq!(test.status, StatusCode::OK, "{}", test.text);
    assert_eq!(test.json["sent"], false, "{}", test.text);
    assert!(
        test.json["error"]
            .as_str()
            .unwrap()
            .contains("did not answer"),
        "{}",
        test.text
    );

    let list = app
        .admin(Method::GET, "/api/v1/system/snmp/destinations", None)
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    assert_eq!(list.body["total"], 2, "{}", list.text);
    assert_eq!(list.json[0]["name"], "NOC");

    // A tenant administrator sees none of it.
    app.create_user_with_role("snmpta", "tenant_admin").await;
    let ta = session(&app, "snmpta").await;
    let res = app
        .send_as(&ta, Method::GET, "/api/v1/system/snmp/destinations", None)
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.text);

    for gone in [&id, &silent_id] {
        let res = app
            .admin(
                Method::DELETE,
                &format!("/api/v1/system/snmp/destinations/{gone}"),
                None,
            )
            .await;
        assert_eq!(res.status, StatusCode::NO_CONTENT, "{}", res.text);
    }
    let res = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/snmp/destinations/{id}"),
            None,
        )
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND, "{}", res.text);
}

#[tokio::test]
async fn the_snmp_catalog_and_mib_are_served() {
    let app = require_app!();
    let res = app
        .admin(Method::GET, "/api/v1/system/snmp/catalog", None)
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    assert_eq!(res.json["enterprise_number"], fcp_snmp::PEN);
    let traps = res.json["traps"].as_array().unwrap();
    assert_eq!(traps.len(), fcp_snmp::catalog::TRAPS.len());
    let down = traps.iter().find(|t| t["name"] == "fcpTrunkDown").unwrap();
    assert_eq!(down["kind"], "raise");
    assert_eq!(down["events"], json!(["trunk.health_changed"]));
    let events = res.json["events"].as_array().unwrap();
    assert_eq!(events.len(), fcp_events::PlatformEvent::EVENT_TYPES.len());
    let ended = events
        .iter()
        .find(|e| e["event_type"] == "call.ended")
        .unwrap();
    assert_eq!(ended["becomes"], "generic");
    assert_eq!(ended["sent_by_default"], false);

    let mib = app
        .admin(Method::GET, "/api/v1/system/snmp/mib", None)
        .await;
    assert_eq!(mib.status, StatusCode::OK);
    assert!(mib.text.starts_with("FCP-MIB DEFINITIONS ::= BEGIN"));
    assert_eq!(mib.text, fcp_snmp::mib::render());
}

#[tokio::test]
async fn the_alarm_table_and_deliveries_are_read() {
    use fcp_core::snmp::{NewAlarm, SnmpDelivery};
    let app = require_app!();
    let manager = StandInManager::start(&["c"], Vec::new()).await;
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/snmp/destinations",
            Some(json!({ "name": "Audit", "host": "127.0.0.1",
                         "port": manager.addr().port(), "version": "v2c",
                         "community": "c" })),
        )
        .await;
    let id = made.json["id"].as_str().unwrap().to_string();
    for n in 1..=3 {
        app.storage
            .raise_snmp_alarm(&NewAlarm {
                alarm_id: format!("fcpTrunkDown/t-{n}@sbc-1"),
                trap: "fcpTrunkDown".into(),
                severity: "major".into(),
                text: format!("Trunk {n} is down"),
                node_id: "sbc-1".into(),
                ..Default::default()
            })
            .await
            .unwrap();
    }
    app.storage
        .clear_snmp_alarm(
            "fcpTrunkDown/t-1@sbc-1",
            &fcp_core::snmp::Damping {
                raises: 4,
                window: Duration::from_secs(600),
            },
        )
        .await
        .unwrap();
    let active = app
        .admin(Method::GET, "/api/v1/system/snmp/alarms?limit=1", None)
        .await;
    assert_eq!(active.status, StatusCode::OK, "{}", active.text);
    assert_eq!(active.body["total"], 2, "{}", active.text);
    assert_eq!(active.json.as_array().unwrap().len(), 1);
    assert!(active.json[0]["cleared_at"].is_null());
    let cursor = active.body["next_cursor"].as_str().unwrap().to_string();
    let next = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/snmp/alarms?limit=1&cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(next.json.as_array().unwrap().len(), 1, "{}", next.text);
    assert_ne!(next.json[0]["alarm_id"], active.json[0]["alarm_id"]);
    let all = app
        .admin(Method::GET, "/api/v1/system/snmp/alarms?all=true", None)
        .await;
    assert_eq!(all.body["total"], 3, "{}", all.text);
    assert!(all
        .json
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["alarm_id"] == "fcpTrunkDown/t-1@sbc-1" && a["cleared_at"].is_string()));

    app.storage
        .record_snmp_deliveries(&[SnmpDelivery {
            destination_id: id.clone(),
            at: SystemTime::now(),
            trap: "fcpTrunkDown".into(),
            event_type: Some("trunk.health_changed".into()),
            alarm_id: Some("fcpTrunkDown/t-2@sbc-1".into()),
            outcome: "sent".into(),
            attempts: 1,
            error: None,
            sender: "events-1".into(),
        }])
        .await
        .unwrap();
    let sent = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/snmp/destinations/{id}/deliveries"),
            None,
        )
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.text);
    assert_eq!(sent.json[0]["outcome"], "sent");
    assert_eq!(sent.json[0]["sender"], "events-1");
    let none = app
        .admin(
            Method::GET,
            "/api/v1/system/snmp/destinations/snmp-nothing/deliveries",
            None,
        )
        .await;
    assert_eq!(none.status, StatusCode::NOT_FOUND, "{}", none.text);

    // Across every destination, each with its name.
    let recent = app
        .admin(Method::GET, "/api/v1/system/snmp/deliveries", None)
        .await;
    assert_eq!(recent.status, StatusCode::OK, "{}", recent.text);
    let row = recent
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["destination_id"] == id.as_str())
        .unwrap_or_else(|| panic!("{}", recent.text));
    assert_eq!(row["destination"], "Audit");
    assert_eq!(row["trap"], "fcpTrunkDown");

    // Acknowledged with a note, by whom; taken away again.
    let alarm = all
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["alarm_id"] == "fcpTrunkDown/t-2@sbc-1")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let ack = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/snmp/alarms/{alarm}/acknowledge"),
            Some(json!({ "note": "carrier ticket 4471" })),
        )
        .await;
    assert_eq!(ack.status, StatusCode::NO_CONTENT, "{}", ack.text);
    let acked = |listed: &serde_json::Value| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == alarm)
            .cloned()
            .unwrap()
    };
    let listed = app
        .admin(Method::GET, "/api/v1/system/snmp/alarms", None)
        .await;
    let a = acked(&listed.json);
    assert_eq!(a["acknowledged_note"], "carrier ticket 4471", "{a}");
    assert!(a["acknowledged_at"].is_string(), "{a}");
    assert!(a["acknowledged_by"].is_string(), "{a}");

    // A raise at another severity takes the acknowledgement away.
    app.storage
        .raise_snmp_alarm(&NewAlarm {
            alarm_id: "fcpTrunkDown/t-2@sbc-1".into(),
            trap: "fcpTrunkDown".into(),
            severity: "critical".into(),
            text: "Trunk 2 is down".into(),
            node_id: "sbc-1".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let listed = app
        .admin(Method::GET, "/api/v1/system/snmp/alarms", None)
        .await;
    assert!(acked(&listed.json)["acknowledged_at"].is_null());

    let ack = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/snmp/alarms/{alarm}/acknowledge"),
            None,
        )
        .await;
    assert_eq!(ack.status, StatusCode::NO_CONTENT, "{}", ack.text);
    let gone = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/system/snmp/alarms/{alarm}/acknowledge"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let listed = app
        .admin(Method::GET, "/api/v1/system/snmp/alarms", None)
        .await;
    assert!(acked(&listed.json)["acknowledged_at"].is_null());

    // A cleared alarm is not acknowledged.
    let cleared = all
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["alarm_id"] == "fcpTrunkDown/t-1@sbc-1")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let refused = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/snmp/alarms/{cleared}/acknowledge"),
            Some(json!({})),
        )
        .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.text);
}

/// A site's own destinations (docs/SNMP.md §2.8, N7): made on the site's
/// page by its tenant, their secrets never returned, kept apart from the
/// platform's and from another tenant's, journaled for the site's link, and
/// refused at a site's own admin.
#[tokio::test]
async fn a_sites_own_destinations_are_kept_for_its_link() {
    use fcp_core::SyncStore;
    let app = require_app!();
    let site = app
        .admin(
            Method::POST,
            "/api/v1/sites",
            Some(json!({ "name": "snmp-site" })),
        )
        .await;
    assert!(site.status.is_success(), "{}", site.text);
    let site_id = site.json["id"].as_str().unwrap().to_string();
    let base = format!("/api/v1/sites/{site_id}/snmp/destinations");
    let head = app.storage.journal_head().await.unwrap();

    let made = app
        .admin(
            Method::POST,
            &base,
            Some(
                json!({ "name": "Branch NOC", "host": "10.9.0.5", "version": "v2c",
                         "community": "branch-secret" }),
            ),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert!(!made.text.contains("branch-secret"), "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    assert_eq!(made.json["has_community"], true);

    // Not the platform's, and the same name may be the platform's too.
    let platform = app
        .admin(Method::GET, "/api/v1/system/snmp/destinations", None)
        .await;
    assert!(!platform.text.contains(&id), "{}", platform.text);
    let twin = app
        .admin(
            Method::POST,
            "/api/v1/system/snmp/destinations",
            Some(
                json!({ "name": "Branch NOC", "host": "10.0.0.1", "version": "v2c",
                         "community": "c" }),
            ),
        )
        .await;
    assert_eq!(twin.status, StatusCode::CREATED, "{}", twin.text);
    let clash = app
        .admin(
            Method::POST,
            &base,
            Some(
                json!({ "name": "branch noc", "host": "10.9.0.6", "version": "v2c",
                         "community": "x" }),
            ),
        )
        .await;
    assert_eq!(clash.status, StatusCode::CONFLICT, "{}", clash.text);

    // Changed without its community, which is kept; the site's switch on.
    let changed = app
        .admin(
            Method::PUT,
            &format!("{base}/{id}"),
            Some(
                json!({ "name": "Branch NOC", "host": "10.9.0.7", "version": "v2c",
                         "filter": { "min_severity": "major" } }),
            ),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["host"], "10.9.0.7");
    let kept = app
        .storage
        .get_site_snmp_destination(&id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.site_id, site_id);
    assert_eq!(kept.tenant_id, app.tenant_a.to_string());
    assert_eq!(kept.destination.community.as_deref(), Some("branch-secret"));

    // Journaled for the tenant's sites.
    let entries = app
        .storage
        .journal_after(&app.tenant_a, head, 1000)
        .await
        .unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e.table == "snmp_destinations" && e.row_id == id),
        "{entries:?}"
    );

    // Another tenant does not see the site, nor its destinations.
    let other = app.admin_in(app.tenant_b, Method::GET, &base, None).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND, "{}", other.text);
    let listed = app.admin(Method::GET, &base, None).await;
    assert_eq!(listed.json.as_array().unwrap().len(), 1, "{}", listed.text);

    let gone = app
        .admin(Method::DELETE, &format!("{base}/{id}"), None)
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    assert!(app
        .storage
        .get_site_snmp_destination(&id)
        .await
        .unwrap()
        .is_none());
    let again = app
        .admin(Method::DELETE, &format!("{base}/{id}"), None)
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.text);
}
