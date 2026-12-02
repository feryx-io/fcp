//! The PSTN providers' stand-ins (`docs/CLOUD_PSTN_PROVIDERS.md` P0)
//! behave as the providers' documentation says, for the requests FCP
//! will send: a connection made, numbers bought and imported, emergency
//! addresses registered later, and the failures FCP must report.

use fcp_testkit::pstn::{StandInTelnyx, StandInTwilio, TelnyxAvailable, TwilioAvailable};
use serde_json::{json, Value};

const SID: &str = "ACtest0000000000000000000000000000";
const TOKEN: &str = "twilio-auth-token";

fn twilio(t: &StandInTwilio) -> (reqwest::Client, String) {
    (
        reqwest::Client::new(),
        format!("{}/2010-04-01/Accounts/{SID}", t.url()),
    )
}

async fn form(
    c: &reqwest::Client,
    url: &str,
    user: &str,
    pass: &str,
    body: &[(&str, &str)],
) -> (u16, Value) {
    let r = c
        .post(url)
        .basic_auth(user, Some(pass))
        .form(body)
        .send()
        .await
        .unwrap();
    let status = r.status().as_u16();
    (status, r.json().await.unwrap_or(Value::Null))
}

async fn get(c: &reqwest::Client, url: &str) -> (u16, Value) {
    let r = c
        .get(url)
        .basic_auth(SID, Some(TOKEN))
        .send()
        .await
        .unwrap();
    let status = r.status().as_u16();
    (status, r.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn twilio_takes_a_trunk_numbers_and_emergency_addresses() {
    let t = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let (c, api) = twilio(&t);
    let post = |url: String, body: Vec<(&'static str, String)>| {
        let c = c.clone();
        async move {
            let body: Vec<(&str, &str)> = body.iter().map(|(k, v)| (*k, v.as_str())).collect();
            form(&c, &url, SID, TOKEN, &body).await
        }
    };

    // The account is checked; a wrong token is refused as Twilio does.
    assert_eq!(get(&c, &format!("{api}.json")).await.0, 200);
    let (status, err) = form(&c, &format!("{api}/Addresses.json"), SID, "wrong", &[]).await;
    assert_eq!((status, err["code"].as_u64()), (401, Some(20003)));
    t.accept_api_key("SKkey", "key-secret");
    let (status, _) = form(
        &c,
        &format!("{api}/SIP/CredentialLists.json"),
        "SKkey",
        "key-secret",
        &[("FriendlyName", "by key")],
    )
    .await;
    assert_eq!(status, 201, "an API key is accepted");

    // The trunk: a domain under pstn.twilio.com, origination without sips:.
    let trunks = format!("{}/v1/Trunks", t.url());
    let (status, _) = post(
        trunks.clone(),
        vec![("DomainName", "fcp.example.com".into())],
    )
    .await;
    assert_eq!(status, 400);
    let (status, trunk) = post(
        trunks.clone(),
        vec![
            ("FriendlyName", "fcp-1".into()),
            ("DomainName", "fcp-1.pstn.twilio.com".into()),
            ("Secure", "true".into()),
        ],
    )
    .await;
    assert_eq!(status, 201);
    let tk = trunk["sid"].as_str().unwrap().to_string();
    let (status, err) = post(
        format!("{trunks}/{tk}/OriginationUrls"),
        vec![("SipUrl", "sips:edge.example.com".into())],
    )
    .await;
    assert_eq!((status, err["code"].as_u64()), (400, Some(21246)));
    let (status, _) = post(
        format!("{trunks}/{tk}/OriginationUrls"),
        vec![
            ("SipUrl", "sip:edge.example.com:5061;transport=tls".into()),
            ("Priority", "10".into()),
            ("Weight", "10".into()),
            ("FriendlyName", "edge".into()),
        ],
    )
    .await;
    assert_eq!(status, 201);

    // A credential list: a weak password refused, a strong one kept.
    let (_, cl) = post(
        format!("{api}/SIP/CredentialLists.json"),
        vec![("FriendlyName", "fcp-1".into())],
    )
    .await;
    let cl = cl["sid"].as_str().unwrap().to_string();
    let creds = format!("{api}/SIP/CredentialLists/{cl}/Credentials.json");
    let (status, _) = post(
        creds.clone(),
        vec![("Username", "fcp".into()), ("Password", "short".into())],
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = post(
        creds.clone(),
        vec![
            ("Username", "fcp".into()),
            ("Password", "Str0ngEnoughPassw0rd".into()),
        ],
    )
    .await;
    assert_eq!(status, 201);
    let (_, listed) = get(&c, &creds).await;
    assert!(
        listed["credentials"][0].get("password").is_none(),
        "never returned"
    );
    let (status, _) = post(
        format!("{trunks}/{tk}/CredentialLists"),
        vec![("CredentialListSid", cl.clone())],
    )
    .await;
    assert_eq!(status, 201);
    let made = t.trunks().into_iter().find(|x| x.sid == tk).unwrap();
    assert!(made.secure);
    assert_eq!(
        made.origination[0].sip_url,
        "sip:edge.example.com:5061;transport=tls"
    );
    assert_eq!(made.credential_lists, vec![cl]);

    // Searching: by area code, with what buying needs; 533 has nothing.
    t.offer([
        TwilioAvailable::us_local("+15125550100", "Austin", "TX"),
        TwilioAvailable {
            address_requirements: "any".into(),
            ..TwilioAvailable::us_local("+15125550101", "Austin", "TX")
        },
        TwilioAvailable::us_local("+12065550100", "Seattle", "WA"),
    ]);
    t.price("US", "local", "1.15");
    let (_, found) = get(
        &c,
        &format!("{api}/AvailablePhoneNumbers/US/Local.json?AreaCode=512"),
    )
    .await;
    let found = found["available_phone_numbers"].as_array().unwrap().clone();
    assert_eq!(found.len(), 2);
    assert_eq!(found[1]["address_requirements"], "any");
    let (_, none) = get(
        &c,
        &format!("{api}/AvailablePhoneNumbers/US/Local.json?AreaCode=533"),
    )
    .await;
    assert_eq!(none["available_phone_numbers"], json!([]));
    let (_, prices) = get(&c, &format!("{}/v1/PhoneNumbers/Countries/US", t.url())).await;
    assert_eq!(prices["phone_number_prices"][0]["current_price"], "1.15");

    // Buying: on the trunk; an address where one is required.
    let numbers = format!("{api}/IncomingPhoneNumbers.json");
    let (status, bought) = post(
        numbers.clone(),
        vec![
            ("PhoneNumber", "+15125550100".into()),
            ("TrunkSid", tk.clone()),
        ],
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(bought["trunk_sid"], tk.as_str());
    let (status, err) = post(
        numbers.clone(),
        vec![("PhoneNumber", "+15125550100".into())],
    )
    .await;
    assert_eq!((status, err["code"].as_u64()), (400, Some(21422)), "sold");
    let (status, err) = post(
        numbers.clone(),
        vec![("PhoneNumber", "+15125550101".into())],
    )
    .await;
    assert_eq!(
        (status, err["code"].as_u64()),
        (400, Some(21615)),
        "an address"
    );
    let address = vec![
        ("CustomerName", "Acme".to_string()),
        ("Street", "1 Main St".into()),
        ("City", "Austin".into()),
        ("Region", "TX".into()),
        ("PostalCode", "78701".into()),
        ("IsoCountry", "US".into()),
    ];
    let (_, plain) = post(format!("{api}/Addresses.json"), address.clone()).await;
    let ad = plain["sid"].as_str().unwrap().to_string();
    let (status, _) = post(
        numbers.clone(),
        vec![
            ("PhoneNumber", "+15125550101".into()),
            ("AddressSid", ad.clone()),
        ],
    )
    .await;
    assert_eq!(status, 201);

    // Emergency: an address not enabled is refused; registration waits.
    let pn = t.number("+15125550100").unwrap().sid;
    let number = format!("{api}/IncomingPhoneNumbers/{pn}.json");
    let (status, _) = post(number.clone(), vec![("EmergencyAddressSid", ad.clone())]).await;
    assert_eq!(status, 400);
    let mut emergency = address.clone();
    emergency.push(("EmergencyEnabled", "true".into()));
    let (_, e) = post(format!("{api}/Addresses.json"), emergency.clone()).await;
    let ead = e["sid"].as_str().unwrap().to_string();
    let (_, n) = post(number.clone(), vec![("EmergencyAddressSid", ead.clone())]).await;
    assert_eq!(n["emergency_address_status"], "pending-registration");
    t.settle();
    let (_, n) = get(&c, &number).await;
    assert_eq!(n["emergency_address_status"], "registered");
    assert_eq!(n["emergency_status"], "Active");
    // Changed only by clearing first.
    let (_, e2) = post(format!("{api}/Addresses.json"), emergency).await;
    let ead2 = e2["sid"].as_str().unwrap().to_string();
    let (status, _) = post(number.clone(), vec![("EmergencyAddressSid", ead2.clone())]).await;
    assert_eq!(status, 400);
    post(number.clone(), vec![("EmergencyAddressSid", String::new())]).await;
    assert_eq!(
        t.number("+15125550100").unwrap().emergency_address_status,
        "pending-unregistration"
    );
    t.settle();
    t.refuse_emergency("+15125550100");
    let (_, n) = post(number.clone(), vec![("EmergencyAddressSid", ead2)]).await;
    assert_eq!(n["emergency_address_status"], "pending-registration");
    t.settle();
    assert_eq!(
        t.number("+15125550100").unwrap().emergency_address_status,
        "registration-failure"
    );

    // Importing: a number that rang elsewhere is taken by the trunk.
    let owned = t.own(
        "+13125550100",
        Some("https://demo.twilio.com/welcome/voice/"),
    );
    let (_, list) = get(&c, &format!("{numbers}?PageSize=2")).await;
    assert_eq!(list["incoming_phone_numbers"].as_array().unwrap().len(), 2);
    assert!(
        list["next_page_uri"].is_string(),
        "three numbers, two a page"
    );
    let (_, n) = post(
        format!("{api}/IncomingPhoneNumbers/{owned}.json"),
        vec![("TrunkSid", tk.clone())],
    )
    .await;
    assert_eq!(n["trunk_sid"], tk.as_str());
    assert!(n["voice_url"].is_null());

    // Throttled, then served; one refusal; release.
    t.throttle(1);
    assert_eq!(get(&c, &format!("{api}.json")).await.0, 429);
    assert_eq!(get(&c, &format!("{api}.json")).await.0, 200);
    t.refuse_next(500, 20500, "Internal Server Error");
    assert_eq!(get(&c, &format!("{api}.json")).await.0, 500);
    let r = c
        .delete(format!("{api}/IncomingPhoneNumbers/{owned}.json"))
        .basic_auth(SID, Some(TOKEN))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 204);
    assert!(t.number("+13125550100").is_none());
    assert!(t
        .requests()
        .iter()
        .any(|(m, p)| m == "DELETE" && p.ends_with(&format!("{owned}.json"))));
}

const KEY: &str = "KEYtelnyx";

async fn telnyx(
    c: &reqwest::Client,
    method: reqwest::Method,
    url: String,
    body: Option<Value>,
) -> (u16, Value) {
    let mut r = c.request(method, url).bearer_auth(KEY);
    if let Some(b) = body {
        r = r.json(&b);
    }
    let r = r.send().await.unwrap();
    let status = r.status().as_u16();
    (status, r.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn telnyx_takes_a_connection_orders_and_emergency_addresses() {
    use reqwest::Method;
    let t = StandInTelnyx::start(KEY).await.unwrap();
    let c = reqwest::Client::new();
    let v2 = format!("{}/v2", t.url());

    let r = c
        .get(format!("{v2}/balance"))
        .bearer_auth("wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["errors"][0]["code"], "10009");
    assert_eq!(
        telnyx(&c, Method::GET, format!("{v2}/balance"), None)
            .await
            .0,
        200
    );

    // A connection: SRTP only over TLS.
    let mut conn = json!({
        "connection_name": "fcp-1",
        "user_name": "fcp1user",
        "password": "Str0ngEnoughPassw0rd",
        "transport_protocol": "UDP",
        "encrypted_media": "SRTP",
        "inbound": {"dnis_number_format": "+e164", "ani_number_format": "+E.164"},
    });
    let (status, err) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/credential_connections"),
        Some(conn.clone()),
    )
    .await;
    assert_eq!(status, 422, "{err}");
    conn["transport_protocol"] = json!("TLS");
    let (status, made) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/credential_connections"),
        Some(conn),
    )
    .await;
    assert_eq!(status, 201);
    let connection = made["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(made["data"]["inbound"]["dnis_number_format"], "+e164");
    let (_, profile) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/outbound_voice_profiles"),
        Some(json!({"name": "fcp-1"})),
    )
    .await;
    assert_eq!(
        profile["data"]["whitelisted_destinations"],
        json!(["US", "CA"])
    );
    let profile = profile["data"]["id"].as_str().unwrap().to_string();
    let (_, patched) = telnyx(
        &c,
        Method::PATCH,
        format!("{v2}/credential_connections/{connection}"),
        Some(json!({"outbound": {"outbound_voice_profile_id": profile}})),
    )
    .await;
    assert_eq!(
        patched["data"]["outbound"]["outbound_voice_profile_id"],
        profile.as_str()
    );
    assert_eq!(
        patched["data"]["inbound"]["dnis_number_format"], "+e164",
        "merged"
    );

    // Search with prices; an order is pending until Telnyx completes it.
    t.offer([
        TelnyxAvailable::us_local("+15125550200", "Austin", "TX"),
        TelnyxAvailable::us_local("+15125550201", "Austin", "TX"),
        TelnyxAvailable::us_local("+12065550200", "Seattle", "WA"),
    ]);
    let (_, found) = telnyx(
        &c,
        Method::GET,
        format!(
            "{v2}/available_phone_numbers?filter[country_code]=US&filter[national_destination_code]=512&filter[limit]=5"
        ),
        None,
    )
    .await;
    assert_eq!(found["data"].as_array().unwrap().len(), 2);
    assert_eq!(found["data"][0]["cost_information"]["monthly_cost"], "1.00");
    let (_, order) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/number_orders"),
        Some(json!({
            "phone_numbers": [{"phone_number": "+15125550200"}],
            "connection_id": connection,
            "customer_reference": "tenant-1",
        })),
    )
    .await;
    assert_eq!(order["data"]["status"], "pending");
    let order = order["data"]["id"].as_str().unwrap().to_string();
    assert!(t.number("+15125550200").is_none(), "not yet");
    t.refuse_order("+15125550201");
    let (_, failing) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/number_orders"),
        Some(json!({"phone_numbers": [{"phone_number": "+15125550201"}]})),
    )
    .await;
    let failing = failing["data"]["id"].as_str().unwrap().to_string();
    t.settle();
    let (_, done) = telnyx(&c, Method::GET, format!("{v2}/number_orders/{order}"), None).await;
    assert_eq!(done["data"]["status"], "success");
    assert!(done["data"]["phone_numbers"][0]["id"].is_string());
    let (_, failed) = telnyx(
        &c,
        Method::GET,
        format!("{v2}/number_orders/{failing}"),
        None,
    )
    .await;
    assert_eq!(failed["data"]["status"], "failure");
    let bought = t.number("+15125550200").unwrap();
    assert_eq!(bought.connection_id.as_deref(), Some(connection.as_str()));
    assert_eq!(bought.customer_reference.as_deref(), Some("tenant-1"));

    // Owned numbers: listed by page and filter; imported by a PATCH.
    let owned = t.own("+13125550200", None);
    let (_, page) = telnyx(
        &c,
        Method::GET,
        format!("{v2}/phone_numbers?page[size]=1&page[number]=2"),
        None,
    )
    .await;
    assert_eq!(page["meta"]["total_results"], 2);
    assert_eq!(page["data"].as_array().unwrap().len(), 1);
    let (_, n) = telnyx(
        &c,
        Method::PATCH,
        format!("{v2}/phone_numbers/{owned}"),
        Some(json!({"connection_id": connection, "tags": ["fcp"]})),
    )
    .await;
    assert_eq!(n["data"]["connection_id"], connection.as_str());

    // Emergency: needs an address; provisioning until settled; can fail.
    let (status, _) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/phone_numbers/{}/actions/enable_emergency", bought.id),
        Some(json!({"emergency_enabled": true})),
    )
    .await;
    assert_eq!(status, 422);
    let (_, address) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/addresses"),
        Some(json!({
            "first_name": "Ann", "last_name": "Lee", "business_name": "Acme",
            "street_address": "1 Main St", "locality": "Austin",
            "administrative_area": "TX", "postal_code": "78701", "country_code": "US",
        })),
    )
    .await;
    let address = address["data"]["id"].as_str().unwrap().to_string();
    let (_, n) = telnyx(
        &c,
        Method::POST,
        format!("{v2}/phone_numbers/{}/actions/enable_emergency", bought.id),
        Some(json!({"emergency_enabled": true, "emergency_address_id": address})),
    )
    .await;
    assert_eq!(n["data"]["emergency_status"], "provisioning");
    t.refuse_emergency("+13125550200");
    telnyx(
        &c,
        Method::POST,
        format!("{v2}/phone_numbers/{owned}/actions/enable_emergency"),
        Some(json!({"emergency_enabled": true, "emergency_address_id": address})),
    )
    .await;
    t.settle();
    assert_eq!(t.number("+15125550200").unwrap().emergency_status, "active");
    assert_eq!(
        t.number("+13125550200").unwrap().emergency_status,
        "provisioning-failed"
    );

    // CNAM: at most 15 letters, digits and spaces.
    let voice = format!("{v2}/phone_numbers/{}/voice", bought.id);
    let (status, _) = telnyx(
        &c,
        Method::PATCH,
        voice.clone(),
        Some(json!({"cnam_listing": {"cnam_listing_enabled": true, "cnam_listing_details": "Acme, Inc. Support Line"}})),
    )
    .await;
    assert_eq!(status, 422);
    let (_, v) = telnyx(
        &c,
        Method::PATCH,
        voice,
        Some(json!({"cnam_listing": {"cnam_listing_enabled": true, "cnam_listing_details": "ACME SUPPORT"}})),
    )
    .await;
    assert_eq!(
        v["data"]["cnam_listing"]["cnam_listing_details"],
        "ACME SUPPORT"
    );

    // A connection with numbers on it stays; numbers are released.
    let (status, _) = telnyx(
        &c,
        Method::DELETE,
        format!("{v2}/credential_connections/{connection}"),
        None,
    )
    .await;
    assert_eq!(status, 422);
    for id in [bought.id.clone(), owned] {
        let (status, _) =
            telnyx(&c, Method::DELETE, format!("{v2}/phone_numbers/{id}"), None).await;
        assert_eq!(status, 200);
    }
    let (status, _) = telnyx(
        &c,
        Method::DELETE,
        format!("{v2}/credential_connections/{connection}"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert!(t.connections().is_empty());

    t.throttle(1);
    let (status, err) = telnyx(&c, Method::GET, format!("{v2}/balance"), None).await;
    assert_eq!(
        (status, err["errors"][0]["code"].as_str()),
        (429, Some("10011"))
    );
    assert_eq!(
        telnyx(&c, Method::GET, format!("{v2}/balance"), None)
            .await
            .0,
        200
    );
}
