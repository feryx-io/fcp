//! Cloud PSTN provider accounts (docs/CLOUD_PSTN_PROVIDERS.md P1), route by
//! route, against the providers' stand-ins: the platform's accounts and
//! the tenants they are offered to, a tenant's own, credentials checked
//! when given and never returned, sealed at rest, and who may do what.

use super::*;
use fcp_core::pstn::PstnAccountStore;
use fcp_core::TrunkStore;
use fcp_testkit::pstn::{StandInTelnyx, StandInTwilio};

const SID: &str = "ACplatform00000000000000000000000";
const TOKEN: &str = "platform-auth-token-1";
const TELNYX_KEY: &str = "KEYtenant-own-key";

fn twilio_account(name: &str, token: &str) -> Value {
    json!({
        "provider": "twilio",
        "name": name,
        "credentials": { "account_sid": SID, "auth_token": token },
    })
}

#[tokio::test]
async fn provider_accounts_are_kept_checked_and_offered() {
    let app = require_app!();
    let twilio = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let telnyx = StandInTelnyx::start(TELNYX_KEY).await.unwrap();
    let app = app.with_pstn(fcp_core::PstnProvidersConfig {
        twilio_api_url: twilio.url().to_string(),
        twilio_trunking_url: twilio.url().to_string(),
        twilio_pricing_url: twilio.url().to_string(),
        telnyx_api_url: telnyx.url().to_string(),
    });
    let accounts = "/api/v1/system/pstn/accounts";

    // Nothing yet. A wrong token is refused in Twilio's words and nothing
    // is kept; missing or mismatched credentials are refused before asking.
    let none = app.admin(Method::GET, accounts, None).await;
    assert_eq!(none.status, StatusCode::OK, "{}", none.text);
    assert_eq!(none.body["total"], 0, "{}", none.text);
    let wrong = app
        .admin(
            Method::POST,
            accounts,
            Some(twilio_account("Main", "wrong")),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST, "{}", wrong.text);
    assert!(
        wrong.text.contains("Twilio: Authenticate"),
        "{}",
        wrong.text
    );
    for (body, says) in [
        (
            json!({ "provider": "twilio", "name": "x" }),
            "credentials are required",
        ),
        (
            json!({ "name": "x", "credentials": {"api_key": "k"} }),
            "provider is required",
        ),
        (
            json!({ "provider": "telnyx", "name": "x", "credentials": {"account_sid": SID} }),
            "api_key alone",
        ),
        (
            json!({ "provider": "twilio", "name": "x", "credentials": {"account_sid": "XY1", "auth_token": "t"} }),
            "starts with AC",
        ),
        (
            json!({ "provider": "twilio", "name": "x", "credentials": {"account_sid": SID, "auth_token": "t"},
                    "settings": {"allowed_countries": ["USA"]} }),
            "two-letter country code",
        ),
    ] {
        let bad = app.admin(Method::POST, accounts, Some(body)).await;
        assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
        assert!(bad.text.contains(says), "{says}: {}", bad.text);
    }
    assert_eq!(
        app.admin(Method::GET, accounts, None).await.body["total"],
        0
    );

    // Made: checked, the SID shown, the token never.
    let made = app
        .admin(Method::POST, accounts, Some(twilio_account("Main", TOKEN)))
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("pstn-"), "{id}");
    assert_eq!(made.json["status"], "ok", "{}", made.text);
    assert_eq!(made.json["account_ref"], SID);
    assert!(made.json["tenant_id"].is_null());
    assert_eq!(
        made.json["settings"]["allowed_countries"],
        json!(["US", "CA"])
    );
    assert!(!made.text.contains(TOKEN), "{}", made.text);
    let twice = app
        .admin(Method::POST, accounts, Some(twilio_account("main", TOKEN)))
        .await;
    assert_eq!(twice.status, StatusCode::CONFLICT, "{}", twice.text);

    // Kept, opened whole.
    let kept = app.storage.get_pstn_account(&id).await.unwrap().unwrap();
    assert_eq!(
        kept.credentials,
        fcp_core::pstn::PstnCredentials::Twilio {
            account_sid: SID.into(),
            api_key_sid: None,
            secret: TOKEN.into(),
        }
    );

    // Changed without credentials: the token stays; with an API key, it is
    // checked first and the key's SID shown.
    let one = format!("{accounts}/{id}");
    let renamed = app
        .admin(
            Method::PUT,
            &one,
            Some(json!({ "name": "Platform", "settings": {"allowed_countries": ["us", "gb"], "tls": false} })),
        )
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.text);
    assert_eq!(renamed.json["name"], "Platform");
    assert_eq!(
        renamed.json["settings"]["allowed_countries"],
        json!(["US", "GB"])
    );
    assert_eq!(renamed.json["settings"]["tls"], false);
    let other = app
        .admin(
            Method::PUT,
            &one,
            Some(json!({ "provider": "telnyx", "name": "x" })),
        )
        .await;
    assert_eq!(other.status, StatusCode::BAD_REQUEST, "{}", other.text);
    twilio.accept_api_key("SKplatformkey", "key-secret");
    let keyed = app
        .admin(
            Method::PUT,
            &one,
            Some(json!({ "name": "Platform", "credentials": {
                "account_sid": SID, "api_key_sid": "SKplatformkey", "api_key_secret": "key-secret" } })),
        )
        .await;
    assert_eq!(keyed.status, StatusCode::OK, "{}", keyed.text);
    assert_eq!(
        keyed.json["account_ref"],
        format!("{SID} (key SKplatformkey)")
    );
    assert!(!keyed.text.contains("key-secret"), "{}", keyed.text);

    // A check: failing once Twilio stops taking the key, in its words;
    // unchecked when Twilio cannot answer; ok again.
    let check = format!("{one}/check");
    let ok = app.admin(Method::POST, &check, None).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text);
    assert_eq!(ok.json["account"]["status"], "ok");
    assert_eq!(ok.json["info"]["name"], "Stand-in");
    twilio.refuse_next(401, 20003, "Authenticate");
    let failing = app.admin(Method::POST, &check, None).await;
    assert_eq!(
        failing.json["account"]["status"], "failing",
        "{}",
        failing.text
    );
    assert_eq!(
        failing.json["account"]["status_reason"],
        "Twilio: Authenticate"
    );
    assert!(failing.json["info"].is_null());
    twilio.refuse_next(503, 20503, "Service Unavailable");
    let unchecked = app.admin(Method::POST, &check, None).await;
    assert_eq!(unchecked.json["account"]["status"], "unchecked");
    let back = app.admin(Method::POST, &check, None).await;
    assert_eq!(back.json["account"]["status"], "ok");
    assert!(back.json["account"]["status_reason"].is_null());
    assert!(back.json["account"]["checked_at"].is_string());

    // Offered to tenant A on terms; listed; changed; an unknown tenant or
    // account refused.
    let a = app.tenant_a.to_string();
    let offer = format!("{one}/tenants/{a}");
    let offered = app
        .admin(Method::PUT, &offer, Some(json!({ "max_numbers": 5 })))
        .await;
    assert_eq!(offered.status, StatusCode::OK, "{}", offered.text);
    assert_eq!(offered.json["may_buy"], true);
    assert_eq!(offered.json["max_numbers"], 5);
    let changed = app
        .admin(Method::PUT, &offer, Some(json!({ "may_buy": false })))
        .await;
    assert_eq!(changed.json["may_buy"], false);
    assert!(changed.json["max_numbers"].is_null());
    let listed = app
        .admin(Method::GET, &format!("{one}/tenants"), None)
        .await;
    assert_eq!(listed.body["total"], 1, "{}", listed.text);
    assert_eq!(listed.json[0]["tenant_id"], a);
    let stranger = app
        .admin(
            Method::PUT,
            &format!("{one}/tenants/{}", TenantId::new()),
            Some(json!({})),
        )
        .await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND, "{}", stranger.text);
    let nothing = app
        .admin(Method::GET, &format!("{accounts}/pstn-nothing"), None)
        .await;
    assert_eq!(nothing.status, StatusCode::NOT_FOUND, "{}", nothing.text);

    // Tenant A's administrator: its own Telnyx account, and the platform's
    // offered, read-only and without its SID or settings.
    app.create_user_with_role("pstnta", "tenant_admin").await;
    let ta = app.login("pstnta", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    let mine = "/api/v1/pstn/accounts";
    let own = app
        .send_as(
            &ta,
            Method::POST,
            mine,
            Some(json!({ "provider": "telnyx", "name": "Our Telnyx",
                         "credentials": { "api_key": TELNYX_KEY } })),
        )
        .await;
    assert_eq!(own.status, StatusCode::CREATED, "{}", own.text);
    let own_id = own.json["id"].as_str().unwrap().to_string();
    assert_eq!(own.json["tenant_id"], a);
    assert!(own.json["account_ref"].is_null());
    assert!(!own.text.contains(TELNYX_KEY), "{}", own.text);
    let both = app.send_as(&ta, Method::GET, mine, None).await;
    assert_eq!(both.body["total"], 2, "{}", both.text);
    assert_eq!(both.json[0]["id"], own_id.as_str());
    let theirs = &both.json[1];
    assert_eq!(theirs["id"], id.as_str());
    assert_eq!(theirs["offer"]["may_buy"], false);
    assert!(theirs["account_ref"].is_null(), "{}", both.text);
    assert!(theirs["settings"].is_null(), "{}", both.text);
    let read = app
        .send_as(&ta, Method::GET, &format!("{mine}/{id}"), None)
        .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    for (method, path, body) in [
        (
            Method::PUT,
            format!("{mine}/{id}"),
            Some(json!({ "name": "Mine now" })),
        ),
        (Method::DELETE, format!("{mine}/{id}"), None),
        (Method::POST, format!("{mine}/{id}/check"), None),
    ] {
        let refused = app.send_as(&ta, method, &path, body).await;
        assert_eq!(
            refused.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            refused.text
        );
    }
    // The platform's own routes are the platform's.
    let refused = app.send_as(&ta, Method::GET, accounts, None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);

    // Its own: read, changed, checked.
    let own_one = format!("{mine}/{own_id}");
    let renamed = app
        .send_as(
            &ta,
            Method::PUT,
            &own_one,
            Some(json!({ "name": "Telnyx" })),
        )
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.text);
    let checked = app
        .send_as(&ta, Method::POST, &format!("{own_one}/check"), None)
        .await;
    assert_eq!(checked.json["account"]["status"], "ok", "{}", checked.text);
    assert_eq!(checked.json["info"]["balance"], "100.00");

    // Tenant B sees none of it; another role in A may not touch it.
    let b = app.admin_in(app.tenant_b, Method::GET, mine, None).await;
    assert_eq!(b.body["total"], 0, "{}", b.text);
    let b_read = app
        .admin_in(app.tenant_b, Method::GET, &own_one, None)
        .await;
    assert_eq!(b_read.status, StatusCode::NOT_FOUND, "{}", b_read.text);
    let b_change = app
        .admin_in(app.tenant_b, Method::DELETE, &own_one, None)
        .await;
    assert_eq!(b_change.status, StatusCode::NOT_FOUND, "{}", b_change.text);
    app.create_user_with_role("pstnte", "telecom_admin").await;
    let te = app.login("pstnte", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    let refused = app.send_as(&te, Method::GET, mine, None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);

    // Withdrawn, the offer goes from A's list; its own account removed; the
    // platform's removed with its offers.
    let withdrawn = app.admin(Method::DELETE, &offer, None).await;
    assert_eq!(
        withdrawn.status,
        StatusCode::NO_CONTENT,
        "{}",
        withdrawn.text
    );
    let again = app.admin(Method::DELETE, &offer, None).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.text);
    let gone = app
        .send_as(&ta, Method::GET, &format!("{mine}/{id}"), None)
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text);
    let removed = app.send_as(&ta, Method::DELETE, &own_one, None).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text);
    app.admin(Method::PUT, &offer, Some(json!({}))).await;
    let removed = app.admin(Method::DELETE, &one, None).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text);
    assert!(app.storage.list_pstn_offers(&id).await.unwrap().is_empty());
    let read = app.admin(Method::GET, &one, None).await;
    assert_eq!(read.status, StatusCode::NOT_FOUND, "{}", read.text);

    app.finish().await;
}

/// `[pstn]` for the connection tests: the stand-ins, FCP's edge over TLS.
fn pstn_config(twilio: &StandInTwilio, telnyx: &StandInTelnyx) -> fcp_core::PstnConfig {
    fcp_core::PstnConfig {
        providers: fcp_core::PstnProvidersConfig {
            twilio_api_url: twilio.url().to_string(),
            twilio_trunking_url: twilio.url().to_string(),
            twilio_pricing_url: twilio.url().to_string(),
            telnyx_api_url: telnyx.url().to_string(),
        },
        edge_uris: vec![
            "sip:edge1.example.com:5061;transport=tls".into(),
            "sip:edge2.example.com:5061;transport=tls".into(),
        ],
        ..Default::default()
    }
}

#[tokio::test]
async fn a_connection_is_both_halves_made_and_kept_together() {
    let app = require_app!();
    let twilio = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let telnyx = StandInTelnyx::start(TELNYX_KEY).await.unwrap();

    // Without FCP's edge nothing is made, and nothing is left at Twilio.
    let bare = app.with_pstn(pstn_config(&twilio, &telnyx).providers);
    let made = bare
        .admin(
            Method::POST,
            "/api/v1/system/pstn/accounts",
            Some(twilio_account("Platform Twilio", TOKEN)),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let platform = made.json["id"].as_str().unwrap().to_string();
    let conn = format!("/api/v1/system/pstn/accounts/{platform}/connection");
    let refused = bare.admin(Method::POST, &conn, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(
        refused.text.contains("[pstn] edge_uris"),
        "{}",
        refused.text
    );
    assert!(twilio.trunks().is_empty());

    // With it: Twilio's trunk to FCP's edge, and a platform trunk to
    // Twilio's domain taking calls from Twilio's ranges.
    let app = bare.with_pstn_config(pstn_config(&twilio, &telnyx));
    let none = app.admin(Method::GET, &conn, None).await;
    assert_eq!(none.status, StatusCode::NOT_FOUND, "{}", none.text);
    let made = app.admin(Method::POST, &conn, None).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let name = made.json["name"].as_str().unwrap().to_string();
    assert!(name.starts_with("fcp-"), "{}", made.text);
    assert!(
        made.json["provider_ids"]["trunk_sid"].is_string(),
        "{}",
        made.text
    );
    assert_eq!(made.json["drift"], json!([]));
    let twilio_trunks = twilio.trunks();
    assert_eq!(twilio_trunks.len(), 1);
    assert_eq!(
        twilio_trunks[0].domain_name,
        format!("{name}.pstn.twilio.com")
    );
    assert!(twilio_trunks[0].secure);
    let again = app.admin(Method::POST, &conn, None).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);

    let trunk_id: fcp_core::TrunkId = made.json["trunk_id"].as_str().unwrap().parse().unwrap();
    let trunk = app.storage.get_trunk(&trunk_id).await.unwrap().unwrap();
    assert_eq!(
        trunk.tenant_id, None,
        "the platform's account makes the platform's trunk"
    );
    assert_eq!(trunk.pstn_account_id.as_deref(), Some(platform.as_str()));
    assert_eq!(trunk.hosts, [format!("{name}.pstn.twilio.com")]);
    assert_eq!(
        trunk.inbound_sources,
        fcp_core::pstn::signalling_ranges(fcp_core::pstn::PstnProviderKind::Twilio)
    );
    assert_eq!(
        trunk.transport.protocol,
        fcp_core::transport::TransportType::Tls
    );
    assert!(trunk.send_e164);
    let creds = trunk.credentials.clone().unwrap();
    assert!(
        twilio.credential_lists()[0]
            .credentials
            .iter()
            .any(|(_, u, p)| *u == creds.username && *p == creds.password),
        "Twilio has the trunk's credentials"
    );
    // Every node reads it with the tenants' trunks; no tenant lists it.
    assert!(app
        .storage
        .list_all_trunks()
        .await
        .unwrap()
        .iter()
        .any(|t| t.id == trunk_id));
    let listed = app.admin(Method::GET, "/api/v1/trunks", None).await;
    assert!(!listed.text.contains(trunk_id.as_str()), "{}", listed.text);

    // Twilio takes only the account's own numbers as caller ID (§3.5): the
    // trunk knows them, and a look keeps them current.
    assert_eq!(trunk.owned_numbers, Some(vec![]));
    twilio.own("+15125550100", None);
    let checked = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/pstn/accounts/{platform}/check"),
            None,
        )
        .await;
    assert_eq!(
        checked.json["connection"]["drift"],
        json!([]),
        "{}",
        checked.text
    );
    let trunk = app.storage.get_trunk(&trunk_id).await.unwrap().unwrap();
    assert_eq!(trunk.owned_numbers, Some(vec!["+15125550100".to_string()]));

    // The tenant's main number, presented when nothing else is accepted,
    // is one of its own.
    let tenant = format!("/api/v1/tenants/{}", app.tenant_a);
    let main = |n: &str| json!({ "calling": { "main_number": n } });
    let refused = app
        .admin(Method::PUT, &tenant, Some(main("+15125550100")))
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.text);
    assert!(
        refused.text.contains("not one of the tenant's numbers"),
        "{}",
        refused.text
    );
    let bad = app
        .admin(Method::PUT, &tenant, Some(main("5125550100")))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let number = app
        .admin(
            Method::POST,
            "/api/v1/phone-numbers",
            Some(json!({ "e164": "+15125550100", "tenant_id": app.tenant_a })),
        )
        .await;
    assert_eq!(number.status, StatusCode::CREATED, "{}", number.text);
    let set = app
        .admin(Method::PUT, &tenant, Some(main("+1 512 555 0100")))
        .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.text);
    assert_eq!(set.json["calling"]["main_number"], "+15125550100");

    // The account cannot go while its connection is there.
    let gone = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/system/pstn/accounts/{platform}"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::CONFLICT, "{}", gone.text);

    // Drift on FCP's side is found by a check and put back by a repair,
    // credentials kept.
    let mut broken = trunk.clone();
    broken.hosts = vec!["somewhere.example.com".into()];
    broken.enabled = false;
    app.storage.put_trunk(broken).await.unwrap();
    let checked = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/pstn/accounts/{platform}/check"),
            None,
        )
        .await;
    assert_eq!(checked.status, StatusCode::OK, "{}", checked.text);
    let drift = checked.json["connection"]["drift"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(drift.len(), 2, "{}", checked.text);
    assert!(checked.text.contains("disabled"), "{}", checked.text);
    let kept = app.admin(Method::GET, &conn, None).await;
    assert_eq!(kept.json["drift"], json!(drift));
    let repaired = app
        .admin(Method::POST, &format!("{conn}/repair"), None)
        .await;
    assert_eq!(repaired.status, StatusCode::OK, "{}", repaired.text);
    assert_eq!(repaired.json["drift"], json!([]));
    let fixed = app.storage.get_trunk(&trunk_id).await.unwrap().unwrap();
    assert!(fixed.enabled);
    assert_eq!(fixed.hosts, trunk.hosts);
    assert_eq!(fixed.credentials, trunk.credentials);
    assert_eq!(twilio.trunks().len(), 1, "Twilio's trunk was reused");

    // A trunk gone is made again, with new credentials Twilio is given.
    app.storage.delete_trunk(&trunk_id).await.unwrap();
    let missing = app.admin(Method::GET, &conn, None).await;
    assert!(missing.json["trunk_id"].is_null(), "{}", missing.text);
    let remade = app
        .admin(Method::POST, &format!("{conn}/repair"), None)
        .await;
    assert_eq!(remade.status, StatusCode::OK, "{}", remade.text);
    let new_id: fcp_core::TrunkId = remade.json["trunk_id"].as_str().unwrap().parse().unwrap();
    let new_trunk = app.storage.get_trunk(&new_id).await.unwrap().unwrap();
    let new_creds = new_trunk.credentials.unwrap();
    assert_ne!(new_creds.username, creds.username);
    assert!(twilio.credential_lists()[0]
        .credentials
        .iter()
        .any(|(_, u, _)| *u == new_creds.username));

    // Removing it takes both halves away; then the account may go.
    let removed = app.admin(Method::DELETE, &conn, None).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text);
    assert!(twilio.trunks().is_empty());
    assert!(app.storage.get_trunk(&new_id).await.unwrap().is_none());
    let gone = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/system/pstn/accounts/{platform}"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);

    // A tenant's own Telnyx account makes a tenant trunk, which the trunks
    // API shows and will not change.
    app.create_user_with_role("pstnconn", "tenant_admin").await;
    let ta = app.login("pstnconn", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    let own = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/accounts",
            Some(json!({ "provider": "telnyx", "name": "Our Telnyx",
                         "credentials": { "api_key": TELNYX_KEY } })),
        )
        .await;
    assert_eq!(own.status, StatusCode::CREATED, "{}", own.text);
    let own_id = own.json["id"].as_str().unwrap().to_string();
    let own_conn = format!("/api/v1/pstn/accounts/{own_id}/connection");
    let made = app.send_as(&ta, Method::POST, &own_conn, None).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let connection_id = made.json["provider_ids"]["connection_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(telnyx.connections().len(), 1);
    assert_eq!(telnyx.fqdns().len(), 2);
    let read = app.send_as(&ta, Method::GET, &own_conn, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert_eq!(read.json["provider_ids"]["connection_id"], connection_id);
    let tenant_trunk = made.json["trunk_id"].as_str().unwrap().to_string();
    let shown = app
        .admin(Method::GET, &format!("/api/v1/trunks/{tenant_trunk}"), None)
        .await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text);
    assert_eq!(shown.json["tenant_id"], app.tenant_a.to_string());
    assert_eq!(shown.json["pstn_account_id"], own_id);
    assert_eq!(shown.json["hosts"], json!(["sip.telnyx.com"]));
    for (method, body) in [
        (Method::PATCH, Some(json!({"enabled": false}))),
        (Method::DELETE, None),
    ] {
        let r = app
            .admin(method, &format!("/api/v1/trunks/{tenant_trunk}"), body)
            .await;
        assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
        assert!(
            r.text.contains("repair or remove the connection"),
            "{}",
            r.text
        );
    }

    // Provider-side drift: the account now allows Great Britain, which
    // Telnyx's outbound profile does not; a repair widens it.
    let wider = app
        .send_as(
            &ta,
            Method::PUT,
            &format!("/api/v1/pstn/accounts/{own_id}"),
            Some(json!({ "name": "Our Telnyx",
                         "settings": { "allowed_countries": ["US", "CA", "GB"] } })),
        )
        .await;
    assert_eq!(wider.status, StatusCode::OK, "{}", wider.text);
    let checked = app
        .send_as(
            &ta,
            Method::POST,
            &format!("/api/v1/pstn/accounts/{own_id}/check"),
            None,
        )
        .await;
    assert!(checked.text.contains("GB"), "{}", checked.text);
    let repaired = app
        .send_as(&ta, Method::POST, &format!("{own_conn}/repair"), None)
        .await;
    assert_eq!(repaired.json["drift"], json!([]), "{}", repaired.text);
    assert_eq!(
        telnyx.profiles()[0]["whitelisted_destinations"],
        json!(["US", "CA", "GB"])
    );

    // A number on it keeps it there.
    telnyx.own("+15551230000", Some(&connection_id));
    let refused = app.send_as(&ta, Method::DELETE, &own_conn, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert!(
        refused.text.contains("1 number is on this connection"),
        "{}",
        refused.text
    );

    // Another tenant cannot see it; the platform's routes do not reach it.
    let platform_view = app
        .admin(
            Method::GET,
            &format!("/api/v1/system/pstn/accounts/{own_id}/connection"),
            None,
        )
        .await;
    assert_eq!(
        platform_view.status,
        StatusCode::NOT_FOUND,
        "{}",
        platform_view.text
    );
}
