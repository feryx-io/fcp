//! FCP's Twilio and Telnyx clients (`docs/CLOUD_PSTN_PROVIDERS.md` P1)
//! against the providers' stand-ins: every method of `PstnProvider` —
//! the check, search with prices, buying, orders, the account's numbers,
//! attaching and releasing, the connection made, described, repaired and
//! removed, and emergency registration — and the failures reported in the
//! provider's own words.

use fcp_api_core::pstn::{
    drift, provider, AddressRequirement, ConnectionSpec, EmergencyAddress, EmergencyStatus,
    NumberKind, NumberSearch, NumberState, OrderState, PstnProvider, Purchase,
};
use fcp_core::pstn::PstnCredentials;
use fcp_core::PstnProvidersConfig;
use fcp_testkit::pstn::{StandInTelnyx, StandInTwilio, TelnyxAvailable, TwilioAvailable};

const SID: &str = "ACtest0000000000000000000000000000";
const TOKEN: &str = "twilio-auth-token";
const TELNYX_KEY: &str = "KEYtest";

fn twilio_config(t: &StandInTwilio) -> PstnProvidersConfig {
    PstnProvidersConfig {
        twilio_api_url: t.url().to_string(),
        twilio_trunking_url: t.url().to_string(),
        twilio_pricing_url: t.url().to_string(),
        ..PstnProvidersConfig::default()
    }
}

fn twilio(t: &StandInTwilio) -> Box<dyn PstnProvider> {
    provider(
        &twilio_config(t),
        &PstnCredentials::Twilio {
            account_sid: SID.into(),
            api_key_sid: None,
            secret: TOKEN.into(),
        },
    )
}

fn telnyx(t: &StandInTelnyx, key: &str) -> Box<dyn PstnProvider> {
    provider(
        &PstnProvidersConfig {
            telnyx_api_url: t.url().to_string(),
            ..PstnProvidersConfig::default()
        },
        &PstnCredentials::Telnyx {
            api_key: key.into(),
        },
    )
}

fn spec(edges: &[&str]) -> ConnectionSpec {
    ConnectionSpec {
        name: "fcp-abc123".into(),
        edge_uris: edges.iter().map(|e| e.to_string()).collect(),
        tls: true,
        username: "fcpabc123".into(),
        password: "Gen3ratedPassw0rd".into(),
        allowed_countries: vec!["US".into(), "CA".into()],
    }
}

fn office() -> EmergencyAddress {
    EmergencyAddress {
        name: "Acme Corp".into(),
        street: "1 Main St".into(),
        city: "Springfield".into(),
        region: "IL".into(),
        postal_code: "62701".into(),
        country: "US".into(),
    }
}

fn search(country: &str, kind: NumberKind) -> NumberSearch {
    NumberSearch {
        country: country.into(),
        kind,
        area_code: None,
        contains: None,
        locality: None,
        limit: 10,
    }
}

const EDGE_1: &str = "sip:edge1.example.com:5061;transport=tls";
const EDGE_2: &str = "sip:edge2.example.com:5061;transport=tls";

#[tokio::test]
async fn twilio_does_what_fcp_asks() {
    let t = StandInTwilio::start(SID, TOKEN).await.unwrap();
    let p = twilio(&t);

    // The check: the account's name; a wrong token in Twilio's words; an
    // API key works as the token does.
    let info = p.check().await.unwrap();
    assert_eq!(info.name.as_deref(), Some("Stand-in"));
    let wrong = provider(
        &twilio_config(&t),
        &PstnCredentials::Twilio {
            account_sid: SID.into(),
            api_key_sid: None,
            secret: "nope".into(),
        },
    );
    let e = wrong.check().await.unwrap_err();
    assert!(e.refused_credentials());
    assert_eq!(e.message, "Twilio: Authenticate");
    t.accept_api_key("SKkey", "key-secret");
    let keyed = provider(
        &twilio_config(&t),
        &PstnCredentials::Twilio {
            account_sid: SID.into(),
            api_key_sid: Some("SKkey".into()),
            secret: "key-secret".into(),
        },
    );
    // Checked on trunks and numbers: Twilio refuses an API key the
    // account itself, as the stand-in does.
    assert_eq!(keyed.check().await.unwrap().name, None);
    // A Restricted key has no trunking permissions, and is told why.
    t.accept_restricted_key("SKrestricted", "restricted-secret");
    let restricted = provider(
        &twilio_config(&t),
        &PstnCredentials::Twilio {
            account_sid: SID.into(),
            api_key_sid: Some("SKrestricted".into()),
            secret: "restricted-secret".into(),
        },
    );
    let e = restricted.check().await.unwrap_err();
    assert!(e.refused_credentials());
    assert!(
        e.message
            .contains("SKrestricted was refused Elastic SIP Trunking")
            && e.message.contains("Standard key"),
        "{}",
        e.message
    );

    // A throttled request is waited out; a refusal is reported as said.
    t.throttle(2);
    p.check().await.unwrap();
    t.refuse_next(500, 20500, "Internal Server Error");
    assert_eq!(
        p.check().await.unwrap_err().message,
        "Twilio: Internal Server Error"
    );

    // The connection: a trunk with FCP's edge in order, TLS, and FCP's
    // credentials as its only termination auth.
    let made = p
        .ensure_connection(&spec(&[EDGE_1, EDGE_2]), None)
        .await
        .unwrap();
    let trunk_sid = made.get("trunk_sid").unwrap().to_string();
    let trunks = t.trunks();
    assert_eq!(trunks.len(), 1);
    assert_eq!(trunks[0].domain_name, "fcp-abc123.pstn.twilio.com");
    assert!(trunks[0].secure);
    let urls: Vec<&str> = trunks[0]
        .origination
        .iter()
        .map(|o| o.sip_url.as_str())
        .collect();
    assert_eq!(urls, [EDGE_1, EDGE_2]);
    assert_eq!(trunks[0].credential_lists.len(), 1);
    let lists = t.credential_lists();
    assert_eq!(lists[0].credentials[0].1, "fcpabc123");
    let state = p.describe_connection(&made).await.unwrap().unwrap();
    assert_eq!(state.termination_host, "fcp-abc123.pstn.twilio.com");
    assert!(drift(&spec(&[EDGE_1, EDGE_2]), &state).is_empty());

    // Made again, nothing changes; asked for another edge order, it is
    // repaired to it.
    let again = p
        .ensure_connection(&spec(&[EDGE_1, EDGE_2]), Some(&made))
        .await
        .unwrap();
    assert_eq!(again, made);
    assert_eq!(t.trunks().len(), 1);
    assert_eq!(t.credential_lists().len(), 1);
    let state = p.describe_connection(&made).await.unwrap().unwrap();
    let found = drift(&spec(&[EDGE_2]), &state);
    assert_eq!(found.len(), 1, "{found:?}");
    p.ensure_connection(&spec(&[EDGE_2]), Some(&made))
        .await
        .unwrap();
    let state = p.describe_connection(&made).await.unwrap().unwrap();
    assert!(drift(&spec(&[EDGE_2]), &state).is_empty());
    assert_eq!(state.edges, ["edge2.example.com:5061"]);

    // Search: candidates with what they need and the country's price.
    t.offer([
        TwilioAvailable::us_local("+12175550100", "Springfield", "IL"),
        TwilioAvailable {
            address_requirements: "any".into(),
            ..TwilioAvailable::us_local("+12175550101", "Springfield", "IL")
        },
    ]);
    t.price("US", "local", "1.15");
    let found = p.search(&search("US", NumberKind::Local)).await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].monthly_cost.as_deref(), Some("1.15"));
    assert_eq!(found[0].currency.as_deref(), Some("USD"));
    assert_eq!(found[0].address_required, AddressRequirement::None);
    assert_eq!(found[1].address_required, AddressRequirement::Any);

    // Buying: at once, on the trunk; one needing an address it was not
    // given fails in Twilio's words while the other is bought.
    let bought = p
        .buy(&Purchase {
            numbers: vec!["+12175550100".into(), "+12175550101".into()],
            connection: Some(made.clone()),
            reference: Some("tenant-acme".into()),
            ..Purchase::default()
        })
        .await
        .unwrap();
    assert_eq!(bought.order_id, None);
    let NumberState::Active { id: pn } = &bought.numbers[0].state else {
        panic!("{:?}", bought.numbers[0]);
    };
    match &bought.numbers[1].state {
        NumberState::Failed { reason } => {
            assert!(reason.contains("Requires an Address"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        t.number("+12175550100").unwrap().trunk_sid.as_deref(),
        Some(trunk_sid.as_str())
    );
    assert!(p.order_status("x").await.is_err());

    // The account's numbers: one already ringing elsewhere is attached,
    // which takes it from where it rang.
    let old = t.own("+13125550199", Some("https://example.com/twiml"));
    let numbers = p.list_numbers().await.unwrap();
    assert_eq!(numbers.len(), 2);
    let elsewhere = numbers.iter().find(|n| n.id == old).unwrap();
    assert_eq!(elsewhere.attached_to, None);
    assert!(elsewhere.rings_elsewhere.is_some());
    let ours = numbers.iter().find(|n| &n.id == pn).unwrap();
    assert_eq!(ours.reference.as_deref(), Some("tenant-acme"));
    p.attach(&old, &made).await.unwrap();
    let moved = t.number("+13125550199").unwrap();
    assert_eq!(moved.trunk_sid.as_deref(), Some(trunk_sid.as_str()));
    assert_eq!(moved.voice_url, None);

    // Emergency: registered later; registered again, left alone; a new
    // address is set only after the old one is cleared.
    let reg = p.register_emergency(pn, &office()).await.unwrap();
    assert_eq!(reg.status, EmergencyStatus::Registering);
    t.settle();
    assert_eq!(
        p.emergency_status(pn).await.unwrap(),
        EmergencyStatus::Registered
    );
    let same = p.register_emergency(pn, &office()).await.unwrap();
    assert_eq!(same.status, EmergencyStatus::Registered);
    assert_eq!(t.addresses().len(), 1);
    let moved_office = EmergencyAddress {
        street: "2 Oak Ave".into(),
        ..office()
    };
    let clearing = p.register_emergency(pn, &moved_office).await.unwrap();
    assert_eq!(clearing.status, EmergencyStatus::Unregistering);
    t.settle();
    assert_eq!(
        p.emergency_status(pn).await.unwrap(),
        EmergencyStatus::Unregistered
    );
    let set = p.register_emergency(pn, &moved_office).await.unwrap();
    assert_eq!(set.status, EmergencyStatus::Registering);
    let refused = "+13125550199";
    t.refuse_emergency(refused);
    p.register_emergency(&old, &office()).await.unwrap();
    t.settle();
    assert!(matches!(
        p.emergency_status(&old).await.unwrap(),
        EmergencyStatus::Failed(_)
    ));

    // Release, twice (the second finds it gone); the connection removed,
    // twice, and described as gone.
    p.release(pn).await.unwrap();
    p.release(pn).await.unwrap();
    assert!(t.number("+12175550100").is_none());
    p.remove_connection(&made).await.unwrap();
    p.remove_connection(&made).await.unwrap();
    assert!(t.trunks().is_empty());
    assert!(t.credential_lists().is_empty());
    assert_eq!(p.describe_connection(&made).await.unwrap(), None);
}

#[tokio::test]
async fn telnyx_does_what_fcp_asks() {
    let t = StandInTelnyx::start(TELNYX_KEY).await.unwrap();
    let p = telnyx(&t, TELNYX_KEY);

    // The check: the balance; a wrong key in Telnyx's words.
    let info = p.check().await.unwrap();
    assert_eq!(info.balance.as_deref(), Some("100.00"));
    assert_eq!(info.currency.as_deref(), Some("USD"));
    let e = telnyx(&t, "KEYwrong").check().await.unwrap_err();
    assert!(e.refused_credentials());
    assert_eq!(e.message, "Telnyx: The API key provided is invalid.");
    t.throttle(1);
    p.check().await.unwrap();

    // The connection: an outbound voice profile limited to the account's
    // countries, an FQDN connection with FCP's credentials over TLS and
    // SRTP, and FCP's edge as its FQDNs.
    let made = p
        .ensure_connection(&spec(&[EDGE_1, EDGE_2]), None)
        .await
        .unwrap();
    let connection_id = made.get("connection_id").unwrap().to_string();
    let connections = t.connections();
    assert_eq!(connections.len(), 1);
    let c = &connections[0];
    assert_eq!(c["record_type"], "fqdn_connection");
    assert_eq!(c["transport_protocol"], "TLS");
    assert_eq!(c["encrypted_media"], "SRTP");
    assert_eq!(c["user_name"], "fcpabc123");
    assert_eq!(c["inbound"]["dnis_number_format"], "+e164");
    assert_eq!(
        c["outbound"]["outbound_voice_profile_id"],
        made.get("outbound_voice_profile_id").unwrap()
    );
    assert_eq!(
        t.profiles()[0]["whitelisted_destinations"],
        serde_json::json!(["US", "CA"])
    );
    assert_eq!(t.fqdns().len(), 2);
    let state = p.describe_connection(&made).await.unwrap().unwrap();
    assert_eq!(state.termination_host, "sip.telnyx.com");
    assert!(
        drift(&spec(&[EDGE_1, EDGE_2]), &state).is_empty(),
        "{state:?}"
    );

    // Drift: countries and an edge changed at Telnyx are found and put
    // back.
    let wider = ConnectionSpec {
        allowed_countries: vec!["US".into(), "CA".into(), "GB".into()],
        ..spec(&[EDGE_1])
    };
    assert_eq!(drift(&wider, &state).len(), 2);
    let again = p.ensure_connection(&wider, Some(&made)).await.unwrap();
    assert_eq!(again, made);
    let state = p.describe_connection(&made).await.unwrap().unwrap();
    assert!(drift(&wider, &state).is_empty(), "{state:?}");
    assert_eq!(t.connections().len(), 1);
    assert_eq!(t.profiles().len(), 1);

    // Search with Telnyx's prices; an order delivered later; an order
    // refused.
    t.offer([
        TelnyxAvailable::us_local("+12175550100", "Springfield", "IL"),
        TelnyxAvailable::us_local("+12175550101", "Springfield", "IL"),
    ]);
    let found = p.search(&search("US", NumberKind::Local)).await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].monthly_cost.as_deref(), Some("1.00"));
    assert_eq!(found[0].locality.as_deref(), Some("Springfield"));
    assert_eq!(found[0].region.as_deref(), Some("IL"));
    let order = p
        .buy(&Purchase {
            numbers: vec!["+12175550100".into()],
            connection: Some(made.clone()),
            reference: Some("tenant-acme".into()),
            ..Purchase::default()
        })
        .await
        .unwrap();
    let order_id = order.order_id.unwrap();
    assert_eq!(order.numbers[0].state, NumberState::Ordering);
    assert_eq!(
        p.order_status(&order_id).await.unwrap().state,
        OrderState::Pending
    );
    t.settle();
    let done = p.order_status(&order_id).await.unwrap();
    assert_eq!(done.state, OrderState::Success);
    let NumberState::Active { id } = &done.numbers[0].state else {
        panic!("{done:?}");
    };
    let n = t.number("+12175550100").unwrap();
    assert_eq!(&n.id, id);
    assert_eq!(n.connection_id.as_deref(), Some(connection_id.as_str()));
    t.refuse_order("+12175550101");
    let refused = p
        .buy(&Purchase {
            numbers: vec!["+12175550101".into()],
            ..Purchase::default()
        })
        .await
        .unwrap();
    t.settle();
    let failed = p.order_status(&refused.order_id.unwrap()).await.unwrap();
    assert_eq!(failed.state, OrderState::Failure);
    assert!(matches!(
        failed.numbers[0].state,
        NumberState::Failed { .. }
    ));
    let unavailable = p
        .buy(&Purchase {
            numbers: vec!["+19995550000".into()],
            ..Purchase::default()
        })
        .await
        .unwrap();
    match &unavailable.numbers[0].state {
        NumberState::Failed { reason } => {
            assert_eq!(reason, "Telnyx: +19995550000 is not available.")
        }
        other => panic!("{other:?}"),
    }

    // The account's numbers; one on no connection attached.
    let other = t.own("+13125550199", None);
    let numbers = p.list_numbers().await.unwrap();
    assert_eq!(numbers.len(), 2);
    assert_eq!(
        numbers.iter().find(|n| n.id == other).unwrap().attached_to,
        None
    );
    assert_eq!(
        numbers
            .iter()
            .find(|n| &n.id == id)
            .unwrap()
            .reference
            .as_deref(),
        Some("tenant-acme")
    );
    p.attach(&other, &made).await.unwrap();
    assert_eq!(
        t.number("+13125550199").unwrap().connection_id.as_deref(),
        Some(connection_id.as_str())
    );

    // Emergency: registered later, then left alone; a refusal reported.
    let reg = p.register_emergency(id, &office()).await.unwrap();
    assert_eq!(reg.status, EmergencyStatus::Registering);
    t.settle();
    assert_eq!(
        p.emergency_status(id).await.unwrap(),
        EmergencyStatus::Registered
    );
    let same = p.register_emergency(id, &office()).await.unwrap();
    assert_eq!(same.status, EmergencyStatus::Registered);
    assert_eq!(t.addresses().len(), 1);
    t.refuse_emergency("+13125550199");
    p.register_emergency(&other, &office()).await.unwrap();
    t.settle();
    assert!(matches!(
        p.emergency_status(&other).await.unwrap(),
        EmergencyStatus::Failed(_)
    ));

    // A connection with numbers on it is not removed: Telnyx's refusal is
    // passed on. Released, it goes, with its FQDNs and profile.
    let e = p.remove_connection(&made).await.unwrap_err();
    assert_eq!(
        e.message,
        "Telnyx: Phone numbers are assigned to this connection."
    );
    p.release(id).await.unwrap();
    p.release(&other).await.unwrap();
    p.release(&other).await.unwrap();
    p.remove_connection(&made).await.unwrap();
    assert!(t.connections().is_empty());
    assert!(t.profiles().is_empty());
    assert!(t.fqdns().is_empty());
    assert_eq!(p.describe_connection(&made).await.unwrap(), None);
}
