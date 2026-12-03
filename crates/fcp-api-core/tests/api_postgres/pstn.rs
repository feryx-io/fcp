//! Cloud PSTN provider accounts (docs/CLOUD_PSTN_PROVIDERS.md P1), route by
//! route, against the providers' stand-ins: the platform's accounts and
//! the tenants they are offered to, a tenant's own, credentials checked
//! when given and never returned, sealed at rest, and who may do what.

use super::*;
use fcp_core::pstn::PstnAccountStore;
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
