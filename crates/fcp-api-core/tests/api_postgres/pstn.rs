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
    // unchecked when Twilio cannot answer; ok again. A key may not read
    // the account itself, so the check names none.
    let check = format!("{one}/check");
    let ok = app.admin(Method::POST, &check, None).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text);
    assert_eq!(ok.json["account"]["status"], "ok");
    assert!(ok.json["info"]["name"].is_null(), "{}", ok.text);
    twilio.refuse_next(401, 20003, "Authenticate");
    let failing = app.admin(Method::POST, &check, None).await;
    assert_eq!(
        failing.json["account"]["status"], "failing",
        "{}",
        failing.text
    );
    let reason = failing.json["account"]["status_reason"]
        .as_str()
        .unwrap_or_default();
    assert!(
        reason.starts_with("Twilio: Authenticate. The API key SKplatformkey was refused"),
        "{reason}"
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

#[tokio::test]
async fn numbers_are_searched_for_and_bought_onto_the_connection() {
    use fcp_core::storage::PhoneNumberStore;
    use fcp_testkit::pstn::{TelnyxAvailable, TwilioAvailable};
    let app = require_app!();
    let twilio = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let telnyx = StandInTelnyx::start(TELNYX_KEY).await.unwrap();
    let config = pstn_config(&twilio, &telnyx);
    let app = app.with_pstn_config(config.clone());
    let sweeper = app.state.clone().with_pstn_config(config);

    // The platform's Twilio account, connected, offered to tenant A for one
    // number.
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/pstn/accounts",
            Some(twilio_account("Platform Twilio", TOKEN)),
        )
        .await;
    let platform = made.json["id"].as_str().unwrap().to_string();
    let conn = app
        .admin(
            Method::POST,
            &format!("/api/v1/system/pstn/accounts/{platform}/connection"),
            None,
        )
        .await;
    assert_eq!(conn.status, StatusCode::CREATED, "{}", conn.text);
    let trunk_sid = conn.json["provider_ids"]["trunk_sid"]
        .as_str()
        .unwrap()
        .to_string();
    let offer = format!(
        "/api/v1/system/pstn/accounts/{platform}/tenants/{}",
        app.tenant_a
    );
    let offered = app
        .admin(Method::PUT, &offer, Some(json!({ "max_numbers": 1 })))
        .await;
    assert_eq!(offered.status, StatusCode::OK, "{}", offered.text);

    app.create_user_with_role("pstnbuyer", "tenant_admin").await;
    let ta = app.login("pstnbuyer", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();

    // Search: what Twilio has, at the price its Pricing API says.
    twilio.offer([
        TwilioAvailable::us_local("+15125550101", "Austin", "TX"),
        TwilioAvailable::us_local("+15125550102", "Austin", "TX"),
    ]);
    twilio.price("US", "local", "1.15");
    let search = app
        .send_as(
            &ta,
            Method::GET,
            &format!("/api/v1/pstn/numbers/search?account_id={platform}&area_code=512"),
            None,
        )
        .await;
    assert_eq!(search.status, StatusCode::OK, "{}", search.text);
    assert_eq!(search.body["total"], 2, "{}", search.text);
    assert_eq!(search.json[0]["monthly_cost"], "1.15", "{}", search.text);
    assert_eq!(search.json[0]["address_required"], "none");
    let bad = app
        .send_as(
            &ta,
            Method::GET,
            &format!("/api/v1/pstn/numbers/search?account_id={platform}&area_code=5x2"),
            None,
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    let mut events = fcp_events::EventSubscriber::subscribe(
        app.event_bus.as_ref(),
        fcp_events::EventFilter::new(),
    )
    .await
    .expect("subscribe");

    // Buy: at once on Twilio, on the connection's trunk, with the price
    // shown kept and audited.
    let buy = |n: &str| {
        json!({ "account_id": platform,
                "numbers": [{ "phone_number": n, "monthly_cost": "1.15", "currency": "USD" }] })
    };
    let bought = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/numbers",
            Some(buy("+15125550101")),
        )
        .await;
    assert_eq!(bought.status, StatusCode::CREATED, "{}", bought.text);
    let n = &bought.json["numbers"][0];
    assert_eq!(n["e164"], "+15125550101");
    assert_eq!(n["carrier"], "Twilio");
    assert_eq!(n["pstn_account_id"], platform);
    assert_eq!(n["provider"]["state"], "active", "{}", bought.text);
    assert_eq!(n["provider"]["monthly_cost"], "1.15");
    let pn = n["provider"]["provider_number_id"].as_str().unwrap();
    let at_twilio = twilio.number("+15125550101").unwrap();
    assert_eq!(at_twilio.sid, pn);
    assert_eq!(at_twilio.trunk_sid.as_deref(), Some(trunk_sid.as_str()));
    let kept = app
        .storage
        .get_phone_number_by_e164("+15125550101")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.tenant_id, app.tenant_a);
    let said = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match events.next().await {
                Some(PlatformEvent::Pstn(fcp_events::PstnEvent::NumberBought {
                    phone_number,
                    tenant_id,
                    monthly_cost,
                    ..
                })) => return Some((phone_number, tenant_id, monthly_cost)),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        said,
        Some((
            "+15125550101".to_string(),
            app.tenant_a,
            Some("1.15".to_string())
        ))
    );
    // The audit row is written after the response, in its own task.
    let mut audit = app
        .admin(Method::GET, "/api/v1/audit-log?limit=20", None)
        .await;
    for _ in 0..50 {
        if audit.text.contains("+15125550101") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        audit = app
            .admin(Method::GET, "/api/v1/audit-log?limit=20", None)
            .await;
    }
    assert!(
        audit.text.contains("+15125550101") && audit.text.contains("1.15"),
        "{}",
        audit.text
    );

    // The offer's limit, a number FCP has, and a platform that stops the
    // tenant buying.
    let over = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/numbers",
            Some(buy("+15125550102")),
        )
        .await;
    assert_eq!(over.status, StatusCode::CONFLICT, "{}", over.text);
    assert!(over.text.contains("may hold 1"), "{}", over.text);
    let again = app
        .admin(Method::PUT, &offer, Some(json!({ "max_numbers": 5 })))
        .await;
    assert_eq!(again.status, StatusCode::OK);
    let twice = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/numbers",
            Some(buy("+15125550101")),
        )
        .await;
    assert_eq!(twice.status, StatusCode::CONFLICT, "{}", twice.text);
    let stopped = app
        .admin(Method::PUT, &offer, Some(json!({ "may_buy": false })))
        .await;
    assert_eq!(stopped.status, StatusCode::OK);
    let refused = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/numbers",
            Some(buy("+15125550102")),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);

    // Telnyx: the tenant's own account, which must be connected first, and
    // an order the sweep follows.
    let own = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/accounts",
            Some(json!({ "provider": "telnyx", "name": "Our Telnyx",
                         "credentials": { "api_key": TELNYX_KEY } })),
        )
        .await;
    let own_id = own.json["id"].as_str().unwrap().to_string();
    telnyx.offer([
        TelnyxAvailable::us_local("+15125550201", "Austin", "TX"),
        TelnyxAvailable::us_local("+15125550202", "Austin", "TX"),
    ]);
    // A Telnyx order succeeds or fails as a whole: the refused number is
    // ordered on its own.
    let order = |n: &str| json!({ "account_id": own_id, "numbers": [{ "phone_number": n, "monthly_cost": "1.00" }] });
    let unconnected = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/numbers",
            Some(order("+15125550201")),
        )
        .await;
    assert_eq!(
        unconnected.status,
        StatusCode::CONFLICT,
        "{}",
        unconnected.text
    );
    let made = app
        .send_as(
            &ta,
            Method::POST,
            &format!("/api/v1/pstn/accounts/{own_id}/connection"),
            None,
        )
        .await;
    let connection_id = made.json["provider_ids"]["connection_id"]
        .as_str()
        .unwrap()
        .to_string();
    telnyx.refuse_order("+15125550202");
    for n in ["+15125550201", "+15125550202"] {
        let ordered = app
            .send_as(&ta, Method::POST, "/api/v1/pstn/numbers", Some(order(n)))
            .await;
        assert_eq!(ordered.status, StatusCode::CREATED, "{}", ordered.text);
        assert!(ordered.json["order_id"].is_string(), "{}", ordered.text);
        let n = &ordered.json["numbers"][0];
        assert_eq!(n["provider"]["state"], "ordering", "{}", ordered.text);
        assert_eq!(n["state"], "reserved", "{}", ordered.text);
    }
    // Nothing settles while the order is pending.
    assert_eq!(
        fcp_api_core::v1::pstn_numbers::sweep_orders(&sweeper).await,
        0
    );
    telnyx.settle();
    assert_eq!(
        fcp_api_core::v1::pstn_numbers::sweep_orders(&sweeper).await,
        2
    );
    let delivered = app
        .storage
        .get_phone_number_by_e164("+15125550201")
        .await
        .unwrap()
        .unwrap();
    let details = delivered.provider.clone().unwrap();
    assert_eq!(details.state, fcp_core::phone_number::ProviderState::Active);
    assert_eq!(
        details.provider_number_id.as_deref(),
        telnyx.number("+15125550201").map(|n| n.id).as_deref()
    );
    assert_eq!(
        telnyx
            .number("+15125550201")
            .unwrap()
            .connection_id
            .as_deref(),
        Some(connection_id.as_str())
    );
    assert_eq!(delivered.state, fcp_core::NumberState::Unassigned);
    let failed = app
        .storage
        .get_phone_number_by_e164("+15125550202")
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(
            failed.provider.unwrap().state,
            fcp_core::phone_number::ProviderState::Failed { .. }
        ),
        "kept as failed until dismissed"
    );
    let failed_said = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match events.next().await {
                Some(PlatformEvent::Pstn(fcp_events::PstnEvent::NumberFailed {
                    phone_number,
                    ..
                })) => return Some(phone_number),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(failed_said.as_deref(), Some("+15125550202"));
    // A failed number is only dismissed.
    let dismissed = app
        .send_as(
            &ta,
            Method::DELETE,
            &format!("/api/v1/phone-numbers/{}", failed.id),
            None,
        )
        .await;
    assert_eq!(
        dismissed.status,
        StatusCode::NO_CONTENT,
        "{}",
        dismissed.text
    );
    assert_eq!(
        fcp_api_core::v1::pstn_numbers::sweep_orders(&sweeper).await,
        0,
        "nothing left on order"
    );
}

#[tokio::test]
async fn numbers_an_account_holds_are_imported_released_and_detached() {
    use fcp_core::storage::PhoneNumberStore;
    let app = require_app!();
    let twilio = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let telnyx = StandInTelnyx::start(TELNYX_KEY).await.unwrap();
    let app = app.with_pstn_config(pstn_config(&twilio, &telnyx));
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/pstn/accounts",
            Some(twilio_account("Platform Twilio", TOKEN)),
        )
        .await;
    let platform = made.json["id"].as_str().unwrap().to_string();
    let base = format!("/api/v1/system/pstn/accounts/{platform}");

    // Numbers on the account before FCP knew it: one ringing a TwiML app,
    // one on nothing, one FCP has typed in already.
    twilio.own(
        "+15125550301",
        Some("https://demo.twilio.com/welcome/voice/"),
    );
    twilio.own("+15125550302", None);
    twilio.own("+15125550303", None);
    let typed = app
        .admin(
            Method::POST,
            "/api/v1/phone-numbers",
            Some(json!({ "e164": "+15125550303", "tenant_id": app.tenant_a })),
        )
        .await;
    assert_eq!(typed.status, StatusCode::CREATED, "{}", typed.text);

    // Without a connection nothing is imported.
    let import =
        |numbers: Value, confirm: bool| json!({ "numbers": numbers, "confirm_moves": confirm });
    let one = |n: &str| json!([{ "phone_number": n, "tenant_id": app.tenant_a }]);
    let early = app
        .admin(
            Method::POST,
            &format!("{base}/numbers/import"),
            Some(import(one("+15125550302"), false)),
        )
        .await;
    assert_eq!(early.status, StatusCode::CONFLICT, "{}", early.text);
    let conn = app
        .admin(Method::POST, &format!("{base}/connection"), None)
        .await;
    assert_eq!(conn.status, StatusCode::CREATED, "{}", conn.text);
    let trunk_sid = conn.json["provider_ids"]["trunk_sid"]
        .as_str()
        .unwrap()
        .to_string();

    let held = app
        .admin(Method::GET, &format!("{base}/numbers"), None)
        .await;
    assert_eq!(held.status, StatusCode::OK, "{}", held.text);
    assert_eq!(held.body["total"], 3, "{}", held.text);
    let by = |n: &str| {
        held.json
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["phone_number"] == n)
            .unwrap()
            .clone()
    };
    assert_eq!(by("+15125550301")["in_fcp"], "new");
    assert!(by("+15125550301")["rings_elsewhere"]
        .as_str()
        .unwrap()
        .contains("demo.twilio.com"));
    assert_eq!(by("+15125550302")["in_fcp"], "new");
    assert!(by("+15125550302")["rings_elsewhere"].is_null());
    assert_eq!(by("+15125550303")["in_fcp"], "elsewhere");

    // A platform account's numbers name their tenant; one ringing an app
    // is taken only when the move is confirmed; one FCP has is refused.
    let unnamed = app
        .admin(
            Method::POST,
            &format!("{base}/numbers/import"),
            Some(import(json!([{ "phone_number": "+15125550302" }]), false)),
        )
        .await;
    assert_eq!(unnamed.status, StatusCode::BAD_REQUEST, "{}", unnamed.text);
    let both = json!([
        { "phone_number": "+15125550301", "tenant_id": app.tenant_a },
        { "phone_number": "+15125550302", "tenant_id": app.tenant_a },
    ]);
    let unconfirmed = app
        .admin(
            Method::POST,
            &format!("{base}/numbers/import"),
            Some(import(both.clone(), false)),
        )
        .await;
    assert_eq!(
        unconfirmed.status,
        StatusCode::CONFLICT,
        "{}",
        unconfirmed.text
    );
    assert!(
        unconfirmed.text.contains("+15125550301") && !unconfirmed.text.contains("+15125550302 ("),
        "{}",
        unconfirmed.text
    );
    assert!(twilio.number("+15125550301").unwrap().trunk_sid.is_none());
    let imported = app
        .admin(
            Method::POST,
            &format!("{base}/numbers/import"),
            Some(import(both, true)),
        )
        .await;
    assert_eq!(imported.status, StatusCode::CREATED, "{}", imported.text);
    assert_eq!(imported.body["total"], 2, "{}", imported.text);
    for n in ["+15125550301", "+15125550302"] {
        assert_eq!(
            twilio.number(n).unwrap().trunk_sid.as_deref(),
            Some(trunk_sid.as_str()),
            "{n} is on the connection"
        );
        let kept = app
            .storage
            .get_phone_number_by_e164(n)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.tenant_id, app.tenant_a);
        assert_eq!(kept.pstn_account_id.as_deref(), Some(platform.as_str()));
    }
    let again = app
        .admin(
            Method::POST,
            &format!("{base}/numbers/import"),
            Some(import(one("+15125550303"), true)),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);
    // The trunk knows them as caller IDs at once.
    let trunk_id: fcp_core::TrunkId = conn.json["trunk_id"].as_str().unwrap().parse().unwrap();
    let owned = app
        .storage
        .get_trunk(&trunk_id)
        .await
        .unwrap()
        .unwrap()
        .owned_numbers
        .unwrap();
    assert!(owned.contains(&"+15125550301".to_string()), "{owned:?}");

    // The account and its connection stay while FCP has its numbers.
    let account_gone = app.admin(Method::DELETE, &base, None).await;
    assert_eq!(
        account_gone.status,
        StatusCode::CONFLICT,
        "{}",
        account_gone.text
    );
    assert!(
        account_gone.text.contains("release or detach"),
        "{}",
        account_gone.text
    );
    let connection_gone = app
        .admin(Method::DELETE, &format!("{base}/connection"), None)
        .await;
    assert_eq!(
        connection_gone.status,
        StatusCode::CONFLICT,
        "{}",
        connection_gone.text
    );

    // A provider's number is not deleted, and is released only with the
    // number typed back.
    let id_of = |n: &str| {
        imported
            .json
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["e164"] == n)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let n301 = id_of("+15125550301");
    let deleted = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/phone-numbers/{n301}"),
            None,
        )
        .await;
    assert_eq!(deleted.status, StatusCode::CONFLICT, "{}", deleted.text);
    let release = format!("/api/v1/phone-numbers/{n301}/release");
    let unconfirmed = app.admin(Method::POST, &release, None).await;
    assert_eq!(
        unconfirmed.status,
        StatusCode::BAD_REQUEST,
        "{}",
        unconfirmed.text
    );
    let wrong = app
        .admin(
            Method::POST,
            &release,
            Some(json!({ "confirm": "+15125550302" })),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST, "{}", wrong.text);
    let released = app
        .admin(
            Method::POST,
            &release,
            Some(json!({ "confirm": "+1 512 555 0301" })),
        )
        .await;
    assert_eq!(released.status, StatusCode::OK, "{}", released.text);
    assert!(twilio.number("+15125550301").is_none(), "gone from Twilio");
    assert!(app
        .storage
        .get_phone_number_by_e164("+15125550301")
        .await
        .unwrap()
        .is_none());

    // Detached: gone from FCP, still on the account.
    let n302 = id_of("+15125550302");
    let detached = app
        .admin(
            Method::POST,
            &format!("/api/v1/phone-numbers/{n302}/detach"),
            None,
        )
        .await;
    assert_eq!(detached.status, StatusCode::NO_CONTENT, "{}", detached.text);
    assert!(twilio.number("+15125550302").is_some());
    assert!(app
        .storage
        .get_phone_number_by_e164("+15125550302")
        .await
        .unwrap()
        .is_none());
    let typed_id = typed.json["id"].as_str().unwrap();
    let not_a_providers = app
        .admin(
            Method::POST,
            &format!("/api/v1/phone-numbers/{typed_id}/detach"),
            None,
        )
        .await;
    assert_eq!(
        not_a_providers.status,
        StatusCode::BAD_REQUEST,
        "{}",
        not_a_providers.text
    );

    // A tenant's own account: its numbers, into the tenant; the platform's
    // are not listed through the tenant's routes.
    app.create_user_with_role("pstnimporter", "tenant_admin")
        .await;
    let ta = app.login("pstnimporter", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    let platform_through_tenant = app
        .send_as(
            &ta,
            Method::GET,
            &format!("/api/v1/pstn/accounts/{platform}/numbers"),
            None,
        )
        .await;
    assert_eq!(
        platform_through_tenant.status,
        StatusCode::NOT_FOUND,
        "{}",
        platform_through_tenant.text
    );
    let own = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/accounts",
            Some(json!({ "provider": "telnyx", "name": "Our Telnyx",
                         "credentials": { "api_key": TELNYX_KEY } })),
        )
        .await;
    let own_id = own.json["id"].as_str().unwrap().to_string();
    let own_base = format!("/api/v1/pstn/accounts/{own_id}");
    app.send_as(&ta, Method::POST, &format!("{own_base}/connection"), None)
        .await;
    telnyx.own("+15125550401", None);
    let listed = app
        .send_as(&ta, Method::GET, &format!("{own_base}/numbers"), None)
        .await;
    assert_eq!(listed.body["total"], 1, "{}", listed.text);
    let imported = app
        .send_as(
            &ta,
            Method::POST,
            &format!("{own_base}/numbers/import"),
            Some(import(json!([{ "phone_number": "+15125550401" }]), false)),
        )
        .await;
    assert_eq!(imported.status, StatusCode::CREATED, "{}", imported.text);
    assert_eq!(imported.json[0]["carrier"], "Telnyx");
    assert!(telnyx
        .number("+15125550401")
        .unwrap()
        .connection_id
        .is_some());
}

/// A provider's number's emergency address registered with its provider
/// (§3.6, P4): asked for when it is set, followed by the sweep, changed on
/// Twilio by clearing the old one first, refused as final with an event,
/// and activation held until it is registered; Telnyx lists the caller name.
#[tokio::test]
async fn a_providers_number_has_its_emergency_address_registered_before_it_activates() {
    use fcp_api_core::pstn_emergency::sweep_emergency;
    use fcp_core::phone_number::EmergencyState;
    use fcp_core::storage::PhoneNumberStore;
    let app = require_app!();
    let twilio = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let telnyx = StandInTelnyx::start(TELNYX_KEY).await.unwrap();
    let config = pstn_config(&twilio, &telnyx);
    let app = app.with_pstn_config(config.clone());
    let sweeper = app.state.clone().with_pstn_config(config);
    let address = |street: &str| {
        json!({ "address1": street, "city": "Austin", "state": "TX",
                "postal_code": "78701", "country": "US" })
    };
    let emergency_of = |e164: &'static str| {
        let storage = app.storage.clone();
        async move {
            storage
                .get_phone_number_by_e164(e164)
                .await
                .unwrap()
                .unwrap()
                .provider
                .unwrap()
                .emergency
                .unwrap()
        }
    };

    // Twilio: the platform's account, a number imported into tenant A.
    let made = app
        .admin(
            Method::POST,
            "/api/v1/system/pstn/accounts",
            Some(twilio_account("Platform Twilio", TOKEN)),
        )
        .await;
    let platform = made.json["id"].as_str().unwrap().to_string();
    let base = format!("/api/v1/system/pstn/accounts/{platform}");
    app.admin(Method::POST, &format!("{base}/connection"), None)
        .await;
    twilio.own("+15125550501", None);
    let imported = app
        .admin(
            Method::POST,
            &format!("{base}/numbers/import"),
            Some(json!({ "numbers": [{ "phone_number": "+15125550501",
                                       "tenant_id": app.tenant_a }] })),
        )
        .await;
    assert_eq!(imported.status, StatusCode::CREATED, "{}", imported.text);
    let id = imported.json[0]["id"].as_str().unwrap().to_string();
    let path = format!("/api/v1/phone-numbers/{id}");

    let mut events = fcp_events::EventSubscriber::subscribe(
        app.event_bus.as_ref(),
        fcp_events::EventFilter::new(),
    )
    .await
    .expect("subscribe");

    // Setting the address asks Twilio to register it; activation waits.
    let set = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "e911_address": address("100 Congress Ave"),
                         "e911_callback": "+15125550501", "cnam": "ACME" })),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.text);
    assert_eq!(
        set.json["provider"]["emergency"], "registering",
        "{}",
        set.text
    );
    // Twilio's caller name stays manual.
    assert!(
        set.json["provider"]["cnam_listed"].is_null(),
        "{}",
        set.text
    );
    let at_twilio = twilio.number("+15125550501").unwrap();
    let first_address = at_twilio.emergency_address_sid.clone().unwrap();
    assert!(twilio
        .addresses()
        .iter()
        .any(|a| a.sid == first_address && a.emergency_enabled));
    let early = app
        .admin(Method::POST, &format!("{path}/activate"), None)
        .await;
    assert_eq!(early.status, StatusCode::BAD_REQUEST, "{}", early.text);
    assert!(early.text.contains("emergency address"), "{}", early.text);
    assert_eq!(sweep_emergency(&sweeper).await, 0, "nothing settled yet");
    twilio.settle();
    assert_eq!(sweep_emergency(&sweeper).await, 1);
    assert_eq!(
        emergency_of("+15125550501").await.state,
        EmergencyState::Registered
    );
    // Re-sending the same address asks nothing more.
    let before = twilio.requests().len();
    let same = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "e911_address": address("100  congress ave") })),
        )
        .await;
    assert_eq!(
        same.json["provider"]["emergency"], "registered",
        "{}",
        same.text
    );
    assert_eq!(twilio.requests().len(), before);
    let active = app
        .admin(Method::POST, &format!("{path}/activate"), None)
        .await;
    assert_eq!(active.status, StatusCode::OK, "{}", active.text);

    // A new address: Twilio clears the old one first, then the sweep sets
    // the new one once it is gone.
    let moved = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "e911_address": address("200 Lavaca St") })),
        )
        .await;
    assert_eq!(
        moved.json["provider"]["emergency"], "unregistering",
        "{}",
        moved.text
    );
    assert_eq!(sweep_emergency(&sweeper).await, 0, "still clearing");
    twilio.settle();
    assert_eq!(
        sweep_emergency(&sweeper).await,
        1,
        "the new address asked for"
    );
    assert_eq!(
        emergency_of("+15125550501").await.state,
        EmergencyState::Registering
    );
    let second_address = twilio
        .number("+15125550501")
        .unwrap()
        .emergency_address_sid
        .unwrap();
    assert_ne!(second_address, first_address);
    twilio.settle();
    assert_eq!(sweep_emergency(&sweeper).await, 1);
    assert_eq!(
        emergency_of("+15125550501").await.state,
        EmergencyState::Registered
    );

    // Telnyx: the tenant's own account; the caller name listed, an invalid
    // one refused, and an address the provider refuses.
    app.create_user_with_role("pstnfixer", "tenant_admin").await;
    let ta = app.login("pstnfixer", PASSWORD).await.json["token"]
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
    let own_base = format!("/api/v1/pstn/accounts/{}", own.json["id"].as_str().unwrap());
    app.send_as(&ta, Method::POST, &format!("{own_base}/connection"), None)
        .await;
    telnyx.own("+15125550502", None);
    let imported = app
        .send_as(
            &ta,
            Method::POST,
            &format!("{own_base}/numbers/import"),
            Some(json!({ "numbers": [{ "phone_number": "+15125550502" }] })),
        )
        .await;
    assert_eq!(imported.status, StatusCode::CREATED, "{}", imported.text);
    let path = format!(
        "/api/v1/phone-numbers/{}",
        imported.json[0]["id"].as_str().unwrap()
    );
    let listed = app
        .send_as(
            &ta,
            Method::PATCH,
            &path,
            Some(json!({ "cnam": "ACME SUPPORT" })),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(listed.json["provider"]["cnam_listed"], "ACME SUPPORT");
    let at_telnyx = telnyx.number("+15125550502").unwrap();
    assert!(at_telnyx.cnam_listing_enabled);
    assert_eq!(
        at_telnyx.cnam_listing_details.as_deref(),
        Some("ACME SUPPORT")
    );
    let invalid = app
        .send_as(
            &ta,
            Method::PATCH,
            &path,
            Some(json!({ "cnam": "Acme, Inc." })),
        )
        .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST, "{}", invalid.text);
    let kept = app.send_as(&ta, Method::GET, &path, None).await;
    assert_eq!(kept.json["cnam"], "ACME SUPPORT", "{}", kept.text);

    telnyx.refuse_emergency("+15125550502");
    let set = app
        .send_as(
            &ta,
            Method::PATCH,
            &path,
            Some(json!({ "e911_address": address("1 Nowhere Rd"),
                         "e911_callback": "+15125550502" })),
        )
        .await;
    assert_eq!(
        set.json["provider"]["emergency"], "registering",
        "{}",
        set.text
    );
    assert!(telnyx
        .number("+15125550502")
        .unwrap()
        .emergency_address_id
        .is_some());
    telnyx.settle();
    assert_eq!(sweep_emergency(&sweeper).await, 1);
    let failed = app.send_as(&ta, Method::GET, &path, None).await;
    assert_eq!(
        failed.json["provider"]["emergency"], "failed",
        "{}",
        failed.text
    );
    assert!(failed.json["provider"]["emergency_reason"].is_string());
    let said = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match events.next().await {
                Some(PlatformEvent::Pstn(fcp_events::PstnEvent::EmergencyRegistrationFailed {
                    phone_number,
                    tenant_id,
                    ..
                })) => return Some((phone_number, tenant_id)),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .ok()
    .flatten();
    assert_eq!(said, Some(("+15125550502".to_string(), app.tenant_a)));
    // A refusal is final until the address is edited: the sweep leaves it.
    assert_eq!(sweep_emergency(&sweeper).await, 0);
    let refused = app
        .send_as(&ta, Method::POST, &format!("{path}/activate"), None)
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.text);
}

/// A provider down or throttling while a number is bought and while its
/// order is followed (`docs/DEEP_TESTING_2.md` D5): throttling is waited
/// out; a provider that fails leaves no number behind, so the purchase can
/// be tried again; an order the sweep cannot read stays on order, and is
/// settled by the next sweep once the provider answers.
#[tokio::test]
async fn a_purchase_and_its_order_ride_out_the_provider_failing() {
    use fcp_core::storage::PhoneNumberStore;
    use fcp_testkit::pstn::TelnyxAvailable;
    let app = require_app!();
    let twilio = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let telnyx = StandInTelnyx::start(TELNYX_KEY).await.unwrap();
    let config = pstn_config(&twilio, &telnyx);
    let app = app.with_pstn_config(config.clone());
    let sweeper = app.state.clone().with_pstn_config(config);
    app.create_user_with_role("pstnfaults", "tenant_admin")
        .await;
    let ta = app.login("pstnfaults", PASSWORD).await.json["token"]
        .as_str()
        .unwrap()
        .to_string();
    let own = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/accounts",
            Some(json!({ "provider": "telnyx", "name": "Faulty Telnyx",
                         "credentials": { "api_key": TELNYX_KEY } })),
        )
        .await;
    assert_eq!(own.status, StatusCode::CREATED, "{}", own.text);
    let own_id = own.json["id"].as_str().unwrap().to_string();
    let made = app
        .send_as(
            &ta,
            Method::POST,
            &format!("/api/v1/pstn/accounts/{own_id}/connection"),
            None,
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    telnyx.offer([
        TelnyxAvailable::us_local("+15125550301", "Austin", "TX"),
        TelnyxAvailable::us_local("+15125550302", "Austin", "TX"),
    ]);
    let order = |n: &str| json!({ "account_id": own_id, "numbers": [{ "phone_number": n, "monthly_cost": "1.00" }] });

    // Down: the purchase is kept as failed with the provider's reason, as
    // a refused one is (`docs/CLOUD_PSTN_PROVIDERS.md` P3), and buying it
    // again tries again in its place.
    telnyx.refuse_next(503, "10007", "Service temporarily unavailable");
    let failed = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/numbers",
            Some(order("+15125550301")),
        )
        .await;
    assert_eq!(failed.status, StatusCode::CREATED, "{}", failed.text);
    assert_eq!(
        failed.json["numbers"][0]["provider"]["state"], "failed",
        "{}",
        failed.text
    );
    assert!(
        failed.json["numbers"][0]["provider"]["reason"]
            .as_str()
            .is_some_and(|r| r.contains("unavailable")),
        "{}",
        failed.text
    );

    // Tried again while throttled: waited out, and ordered.
    telnyx.throttle(2);
    let ordered = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/pstn/numbers",
            Some(order("+15125550301")),
        )
        .await;
    assert_eq!(ordered.status, StatusCode::CREATED, "{}", ordered.text);
    assert_eq!(ordered.json["numbers"][0]["provider"]["state"], "ordering");
    assert_eq!(
        ordered.json["numbers"][0]["id"], failed.json["numbers"][0]["id"],
        "the failed row, tried again"
    );

    // The sweep while the provider throttles everything: nothing settled,
    // still on order.
    telnyx.settle();
    telnyx.throttle(1000);
    assert_eq!(
        fcp_api_core::v1::pstn_numbers::sweep_orders(&sweeper).await,
        0
    );
    let held = app
        .storage
        .get_phone_number_by_e164("+15125550301")
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(
            held.provider.as_ref().map(|p| &p.state),
            Some(fcp_core::phone_number::ProviderState::Ordering { .. })
        ),
        "a sweep that could not read the order changed it: {:?}",
        held.provider
    );

    // Answering again: the next sweep settles it.
    telnyx.throttle(0);
    assert_eq!(
        fcp_api_core::v1::pstn_numbers::sweep_orders(&sweeper).await,
        1
    );
    let delivered = app
        .storage
        .get_phone_number_by_e164("+15125550301")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        delivered.provider.unwrap().state,
        fcp_core::phone_number::ProviderState::Active
    );
}
