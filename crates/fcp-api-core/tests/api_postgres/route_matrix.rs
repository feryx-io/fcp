//! Every route, every tenant, every role (docs/DEEP_TESTING.md D3).
//!
//! Two probes generated from `route_permissions::ROUTES`, so a route added
//! to the table is probed without anyone remembering to:
//!
//! - **Another tenant's ids.** Tenant B is seeded with one of everything;
//!   tenant A's administrator then calls every route naming an object with
//!   B's ids. Nothing may answer 2xx, nothing may answer 5xx, and B's
//!   objects read the same afterwards. The list routes are called with the
//!   platform's tenant header naming B, and must not show B's ids.
//! - **Every role.** A user of each built-in role calls every gated route
//!   with ids that name nothing. The permission table says who passes: a
//!   role without the permission gets 403, a role with it gets anything
//!   but 401 or 403.
//!
//! Both collect every disagreement and fail once, listing them all. Their
//! requests carry `route_log::PROBE_HEADER`, so they do not count toward
//! `scripts/check-routes-called.py`: a route is called by a test of what
//! it does.

use super::*;
use fcp_api_core::route_permissions::{Gate, ROUTES};
use fcp_core::permissions::{roles_have_permission, Permission, UserRole};
use futures_util::FutureExt;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The routes `fcp-admin` binds on top of the API's router; this harness
/// serves only the API's, so they answer the router's 404 here.
fn bound_elsewhere(path: &str) -> bool {
    path.starts_with("/cluster/")
        || path.starts_with("/system/services")
        || path.starts_with("/system/storage")
        || path.starts_with("/logs")
}

/// `template` with each `:param` replaced by `fill(prefix)`, where
/// `prefix` is the template up to the parameter (`/groups/:id/members`
/// for `:username` in `/groups/:id/members/:username`). `None` when a
/// parameter has no value.
fn concrete(template: &str, fill: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut so_far = String::new();
    for seg in template.split('/').filter(|s| !s.is_empty()) {
        if seg.starts_with(':') {
            let value = fill(&so_far)?;
            out.push('/');
            out.push_str(&urlencode(&value));
        } else {
            out.push('/');
            out.push_str(seg);
        }
        so_far.push('/');
        so_far.push_str(seg);
    }
    Some(out)
}

fn urlencode(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            c => {
                let mut buf = [0u8; 4];
                c.encode_utf8(&mut buf)
                    .bytes()
                    .map(|b| format!("%{b:02X}"))
                    .collect()
            }
        })
        .collect()
}

fn method_of(m: &str) -> Method {
    m.parse().expect("a method")
}

/// Send one request, catching a panic in the harness's contract check so
/// the probe can report it with the rest.
async fn probe(
    app: &App,
    token: &str,
    method: Method,
    path: &str,
    extra: &[(&str, &str)],
    body: Option<Value>,
) -> Result<Response, String> {
    let header = format!("Bearer {token}");
    let mut headers = vec![
        (AUTH_HEADER, header.as_str()),
        (fcp_api_core::route_log::PROBE_HEADER, "1"),
    ];
    headers.extend_from_slice(extra);
    std::panic::AssertUnwindSafe(app.send(method, path, &headers, body))
        .catch_unwind()
        .await
        .map_err(|p| {
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "panic".into())
        })
}

/// The body each collection was seeded with, by its path: the site probe
/// makes another of the same.
static SEED_BODIES: std::sync::Mutex<BTreeMap<String, Value>> =
    std::sync::Mutex::new(BTreeMap::new());

/// Tenant B's objects, by the template prefix that names them.
struct Seeded {
    /// `/devices` → B's device id, `/groups/:id/members` → B's member …
    ids: HashMap<&'static str, String>,
    /// Every id and name of B's the probe must never see.
    secrets: BTreeSet<String>,
}

/// Create `body` at `path` in tenant B as the platform; the new object's
/// field `field`.
async fn make_in_b(app: &App, path: &str, body: Value, field: &str) -> String {
    SEED_BODIES
        .lock()
        .unwrap()
        .entry(path.to_string())
        .or_insert_with(|| body.clone());
    let b = app.tenant_b.to_string();
    let res = app
        .send(
            Method::POST,
            path,
            &[(AUTH_HEADER, BEARER), ("x-fcp-tenant-id", b.as_str())],
            Some(body),
        )
        .await;
    assert!(
        res.status.is_success(),
        "seed {path} in tenant B: {} {}",
        res.status,
        res.text
    );
    let mut v = &res.json;
    for part in field.split('.') {
        v = &v[part];
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => panic!("seed {path}: no {field} in {}", other),
    }
}

/// One of everything in tenant B.
async fn seed_tenant_b(app: &App) -> Seeded {
    let b = app.tenant_b;
    let mut ids: HashMap<&'static str, String> = HashMap::new();

    let user = "bravo-user";
    let user_id = make_in_b(
        app,
        "/api/v1/users",
        json!({"username": user, "password": PASSWORD, "role": "end_user",
               "extension": "2901", "tenant_id": b}),
        "id",
    )
    .await;
    ids.insert("/users", user.into());
    ids.insert("/users/by-id", user_id.clone());
    ids.insert("/me/executives", user_id.clone());

    let group = make_in_b(app, "/api/v1/groups", json!({"name": "Bravo group"}), "id").await;
    let b_hdr = b.to_string();
    let added = app
        .send(
            Method::POST,
            &format!("/api/v1/groups/{group}/members"),
            &[(AUTH_HEADER, BEARER), ("x-fcp-tenant-id", b_hdr.as_str())],
            Some(json!({"username": user})),
        )
        .await;
    assert!(added.status.is_success(), "group member: {}", added.text);
    ids.insert("/groups", group);
    ids.insert("/groups/:id/members", user.into());

    let recorder = make_in_b(
        app,
        "/api/v1/siprec/servers",
        json!({"name": "Bravo recorder", "uri": "sip:rec@bravo.example.com"}),
        "id",
    )
    .await;
    ids.insert("/siprec/servers", recorder);

    let location = make_in_b(
        app,
        "/api/v1/locations",
        json!({"name": "Bravo site", "address_line1": "1 Bravo Way", "city": "Troy",
               "state": "NY", "postal_code": "12180", "country": "US",
               "e911_callback_number": "+15185550999"}),
        "id",
    )
    .await;
    ids.insert("/locations", location.clone());
    ids.insert(
        "/emergency/networks",
        make_in_b(
            app,
            "/api/v1/emergency/networks",
            json!({"cidr": "10.77.0.0/24", "location_id": location, "name": "Bravo LAN"}),
            "id",
        )
        .await,
    );

    let device = make_in_b(
        app,
        "/api/v1/devices",
        json!({"name": "Bravo phone", "device_type": "desk_phone", "tenant_id": b,
               "mac_address": "00:15:65:B0:B0:01", "owner_user_id": user_id, "model": "T54W"}),
        "id",
    )
    .await;
    ids.insert("/devices", device.clone());

    // An allow and a capture of B's device (docs/CALL_DIAGNOSTICS.md §3).
    {
        use fcp_core::device_capture::DeviceCaptureStore;
        use fcp_core::device_capture::{AllowSubject, CaptureAllow, DeviceCapture};
        let device_id: fcp_core::DeviceId = device.parse().expect("a device id");
        let allow = CaptureAllow {
            id: uuid::Uuid::new_v4(),
            tenant_id: b,
            subject: AllowSubject::Device { device_id },
            until: std::time::SystemTime::now() + std::time::Duration::from_secs(86_400),
            reason: Some("bravo-capture-reason".into()),
            created_by: "seed".into(),
            created_at: std::time::SystemTime::now(),
        };
        app.storage.put_capture_allow(&allow).await.expect("allow");
        ids.insert("/captures/allows", format!("allow-{}", allow.id.simple()));
        let id = uuid::Uuid::new_v4();
        let capture = DeviceCapture {
            id,
            tenant_id: b,
            device_id,
            user_id: user_id.parse().expect("a user id"),
            call_id: None,
            size: 4,
            sha256: "00".repeat(32),
            file_key: DeviceCapture::key_for(&b, &id),
            subject_keys: Vec::new(),
            uploaded_at: std::time::SystemTime::now(),
            expires_at: std::time::SystemTime::now() + std::time::Duration::from_secs(86_400),
        };
        app.storage
            .put_device_capture(&capture)
            .await
            .expect("capture");
        ids.insert("/captures", format!("cap-{}", id.simple()));
    }
    // B's own provider account, kept directly: through the route it would
    // be checked with the real provider (docs/CLOUD_PSTN_PROVIDERS.md).
    {
        use fcp_core::pstn::{
            PstnAccount, PstnAccountSettings, PstnAccountStatus, PstnAccountStore, PstnCredentials,
            PstnProviderKind,
        };
        let account = PstnAccount {
            id: PstnAccount::new_id(),
            tenant_id: Some(b),
            provider: PstnProviderKind::Telnyx,
            name: "Bravo Telnyx".into(),
            credentials: PstnCredentials::Telnyx {
                api_key: "KEYbravo".into(),
            },
            settings: PstnAccountSettings::default(),
            status: PstnAccountStatus::Unchecked,
            status_reason: None,
            checked_at: None,
            created_by: Some("seed".into()),
            created_at: std::time::SystemTime::now(),
            updated_at: std::time::SystemTime::now(),
        };
        app.storage
            .put_pstn_account(&account)
            .await
            .expect("pstn account");
        ids.insert("/pstn/accounts", account.id);
    }

    let trunk = make_in_b(
        app,
        "/api/v1/trunks",
        json!({"name": "bravo-trunk", "hosts": ["sip.bravo.example.net"],
               "transport_protocol": "udp"}),
        "id",
    )
    .await;
    ids.insert("/trunks", trunk.clone());

    let number = make_in_b(
        app,
        "/api/v1/phone-numbers",
        json!({"e164": "+15550009901", "tenant_id": b}),
        "id",
    )
    .await;
    ids.insert("/phone-numbers", number.clone());
    let number2 = make_in_b(
        app,
        "/api/v1/phone-numbers",
        json!({"e164": "+15550009902", "tenant_id": b}),
        "id",
    )
    .await;
    let binding = make_in_b(
            app,
            "/api/v1/line-bindings",
            json!({"phone_number_id": number2, "owner_user_id": user_id,
                   "binding_type": "user", "tenant_id": b,
                   "devices": [{"device_id": device, "priority": 1, "line_appearance": 1, "shared_line": false, "enabled": true}]}),
            "id",
        )
        .await;
    ids.insert("/line-bindings", binding.clone());

    ids.insert(
        "/extensions",
        make_in_b(
            app,
            "/api/v1/extensions",
            // Long enough that no timestamp's fraction contains it by chance.
            json!({"number": "29473816", "target": {"type": "user", "id": user_id}}),
            "number",
        )
        .await,
    );
    ids.insert(
        "/voicemail/mailboxes",
        make_in_b(
            app,
            "/api/v1/voicemail/mailboxes",
            json!({"pin": "4829", "user_id": user_id, "tenant_id": b,
                   "line_binding_id": binding}),
            "id",
        )
        .await,
    );
    ids.insert("/voicemail/mailboxes/:id/greetings", "unavailable".into());
    ids.insert(
        "/flows",
        make_in_b(
            app,
            "/api/v1/flows",
            hangup_flow("bravo-flow", "Bravo flow"),
            "id",
        )
        .await,
    );
    ids.insert("/flows/:id/versions", "1".into());
    ids.insert(
        "/prompts",
        make_in_b(
            app,
            "/api/v1/prompts",
            json!({"name": "bravo-welcome", "source_type": "file"}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/config-templates",
        make_in_b(
            app,
            "/api/v1/config-templates",
            json!({"name": "Bravo template", "vendor": "yealink", "template_body": TEMPLATE}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/classes-of-service",
        make_in_b(
            app,
            "/api/v1/classes-of-service",
            json!({"name": "Bravo class", "allowed": ["internal"]}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/schedules",
        make_in_b(
            app,
            "/api/v1/schedules",
            json!({"name": "Bravo hours", "timezone": "America/New_York",
                   "weekly": [{"days": ["Mon"], "start": "09:00", "end": "17:00"}]}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/speech/accounts",
        make_in_b(
            app,
            "/api/v1/speech/accounts",
            json!({"name": "Bravo voices", "kind": "openai", "secret": "sk-bravo"}),
            "id",
        )
        .await,
    );
    // B's cap on its own account (docs/SPEECH_CAPS.md).
    let b_account = format!(
        "account:{}",
        ids["/speech/accounts"].trim_start_matches("speech-")
    );
    let b_str = b.to_string();
    let capped = app
        .send(
            Method::PUT,
            &format!("/api/v1/speech/caps/{b_account}"),
            &[(AUTH_HEADER, BEARER), ("x-fcp-tenant-id", b_str.as_str())],
            Some(json!({"monthly_characters": 1234})),
        )
        .await;
    assert!(
        capped.status.is_success(),
        "seed a cap in tenant B: {}",
        capped.text
    );
    ids.insert("/speech/caps", b_account);
    ids.insert(
        "/phone-models",
        make_in_b(
            app,
            "/api/v1/phone-models",
            json!({"vendor": "snom", "name": "Bravo 1"}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/parking/lots",
        make_in_b(
            app,
            "/api/v1/parking/lots",
            json!({"name": "Bravo lot", "first": "880", "last": "889"}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/lcr-routes",
        make_in_b(
            app,
            "/api/v1/lcr-routes",
            json!({"prefix": "+49", "trunk_id": trunk, "cost_per_minute": 0.01}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/routing/rules",
        make_in_b(
            app,
            "/api/v1/routing/rules",
            json!({"name": "bravo-rule", "priority": 10, "enabled": true,
                   "action": "route_to_trunk", "destination_pattern": "^\\+49",
                   "target_trunk_id": trunk}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/queue-configs",
        make_in_b(
            app,
            "/api/v1/queue-configs",
            json!({"name": "bravo-queue", "extension": "2700", "strategy": "longest_idle"}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/hunt-groups",
        make_in_b(
            app,
            "/api/v1/hunt-groups",
            json!({"extension": "2750", "name": "bravo-hunt", "members": ["2001"]}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/pickup-groups",
        make_in_b(
            app,
            "/api/v1/pickup-groups",
            json!({"name": "bravo-pickup", "members": ["2001"]}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/account-codes/matter-codes",
        make_in_b(
            app,
            "/api/v1/account-codes/matter-codes",
            json!({"code": "2760"}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/account-codes/authorization-codes",
        make_in_b(
            app,
            "/api/v1/account-codes/authorization-codes",
            json!({"name": "bravo-fac", "code": "2761"}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/rate-plans",
        make_in_b(
            app,
            "/api/v1/rate-plans",
            json!({"name": "Bravo plan", "currency": "USD", "default_rate_per_minute": 0.02}),
            "id",
        )
        .await,
    );
    let site = make_in_b(app, "/api/v1/sites", json!({"name": "bravo-site"}), "id").await;
    ids.insert(
        "/sites/:id/snmp/destinations",
        make_in_b(
            app,
            &format!("/api/v1/sites/{site}/snmp/destinations"),
            json!({"name": "Bravo NOC", "host": "10.20.0.1", "version": "v2c", "community": "bravo"}),
            "id",
        )
        .await,
    );
    ids.insert("/sites", site);
    // A webinar, so its registrations are routes to probe.
    let meeting = make_in_b(
        app,
        "/api/v1/conferences/meetings",
        json!({"room_number": "2800", "name": "Bravo room", "owner_id": user_id, "kind": "webinar"}),
        "id",
    )
    .await;
    {
        use fcp_core::webinar::{Registrant, RegistrantStore};
        let r = Registrant::new(app.tenant_b, meeting.clone(), "Bravo registrant", None);
        fcp_storage_postgres::sittings::PostgresRegistrantStore::new(app.storage.pool().clone())
            .put_registrant(&r)
            .await
            .unwrap();
        ids.insert("/conferences/meetings/:id/registrants", r.id);
    }
    ids.insert("/conferences/meetings", meeting);
    ids.insert(
        "/compliance/holds",
        make_in_b(
            app,
            "/api/v1/compliance/holds",
            json!({"matter": "Bravo v. Alpha", "reason": "litigation",
                   "subjects": [{"type": "user", "username": user}], "classes": ["cdr"]}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/identity-providers",
        make_in_b(
            app,
            "/api/v1/identity-providers",
            json!({"name": "Bravo SSO", "client_secret": "bravo-secret",
                   "settings": {"issuer": "https://idp.bravo.example", "client_id": "bravo"}}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/compliance/subject-requests",
        make_in_b(
            app,
            "/api/v1/compliance/subject-requests",
            json!({"kind": "export", "subjects": [{"type": "user", "username": user}]}),
            "id",
        )
        .await,
    );

    ids.insert(
        "/webhooks",
        make_in_b(
            app,
            "/api/v1/webhooks",
            json!({"url": "http://127.0.0.1:9/bravo"}),
            "webhook.id",
        )
        .await,
    );
    ids.insert("/webhooks/:id/deliveries", "no-such-delivery".into());
    let plan = ids["/rate-plans"].clone();
    ids.insert(
        "/rate-plans/:id/rates",
        make_in_b(
            app,
            &format!("/api/v1/rate-plans/{plan}/rates"),
            json!({"prefix": "1555", "rate_per_minute": 0.05}),
            "id",
        )
        .await,
    );
    ids.insert(
        "/users/:username/identities",
        ids["/identity-providers"].clone(),
    );
    // The user's identity at B's provider, as a sign-in leaves it.
    {
        use fcp_core::identity::{IdentityStore, UserIdentity};
        let identity = UserIdentity {
            provider_id: ids["/identity-providers"].parse().expect("a provider id"),
            subject: "bravo-subject".into(),
            user_id: user_id.parse().expect("a user id"),
            tenant_id: b,
            email: None,
            created_at: std::time::SystemTime::now(),
            last_sign_in_at: None,
        };
        app.storage
            .put_user_identity(&identity)
            .await
            .expect("identity");
    }
    ids.insert("/registrations/:aor", format!("sip:{user}@10.77.0.9:5060"));
    ids.insert("/presence/:aor/watchers", "no-such-subscription".into());
    let image = {
        let res = app
            .send_multipart(
                ADMIN_TOKEN,
                "/api/v1/firmware",
                &[
                    ("vendor", None, b"yealink".as_slice()),
                    ("version", None, b"96.86.0.90".as_slice()),
                    ("models", None, b"T5*".as_slice()),
                    (
                        "file",
                        Some(("T54W-96.86.0.90.rom", "application/octet-stream")),
                        b"bravo firmware".as_slice(),
                    ),
                ],
            )
            .await;
        assert_eq!(res.status, StatusCode::CREATED, "firmware: {}", res.text);
        res.json["id"].as_str().unwrap().to_string()
    };
    ids.insert("/firmware", image.clone());
    ids.insert(
        "/firmware/targets",
        make_in_b(
            app,
            "/api/v1/firmware/targets",
            json!({"vendor": "yealink", "model_pattern": "T5*", "image_id": image}),
            "id",
        )
        .await,
    );
    let uploaded = {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/branding/assets")
            .header(AUTH_HEADER, BEARER)
            .header("x-fcp-tenant-id", b_hdr.as_str())
            .header(header::CONTENT_TYPE, "image/png")
            .body(Body::from(tiny_png(8, 8, 0xb0)))
            .unwrap();
        let res = app.router.clone().oneshot(request).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        assert!(status.is_success(), "branding asset: {status} {v}");
        v["sha256"].as_str().expect("sha256").to_string()
    };
    ids.insert("/branding/assets", uploaded);

    // What has no create route: written by phones, nodes and the call path.
    let mac = "00:15:65:B0:B0:02";
    fcp_core::provisioning::ProvisioningStore::note_pending_device(
        app.storage.as_ref(),
        &fcp_core::provisioning::PendingDevice {
            tenant_id: b,
            mac_address: mac.into(),
            first_seen: SystemTime::now(),
            last_seen: SystemTime::now(),
            address: Some("10.77.0.20".into()),
            user_agent: Some("Yealink SIP-T54W 96.86.0.70".into()),
            vendor: None,
            model: Some("T54W".into()),
            firmware: None,
            fetches: 1,
        },
    )
    .await
    .expect("pending phone");
    ids.insert("/provisioning/pending", mac.into());
    let hoteling = fcp_core::HotelingSession::start(
        b,
        device.parse().unwrap(),
        user_id.parse().unwrap(),
        Duration::from_secs(3600),
    );
    let hoteling_id = hoteling.id.to_string();
    fcp_core::hoteling::HotelingStore::start_hoteling_session(app.storage.as_ref(), hoteling)
        .await
        .expect("hoteling session");
    ids.insert("/hoteling/sessions", hoteling_id);
    let message = fcp_core::VoicemailMessage::new(
        ids["/voicemail/mailboxes"].clone(),
        "+15550004444".into(),
        5,
        "/vm/bravo.wav".into(),
    );
    {
        use fcp_core::storage::VoicemailStore;
        app.storage.put_message(message.clone()).await.unwrap();
    }
    ids.insert("/voicemail/messages", message.id.clone());
    let token_id = fcp_core::ApiTokenId::new();
    fcp_core::storage::ApiTokenStore::create_api_token(
        app.dyn_storage
            .api_token_store()
            .expect("token store")
            .as_ref(),
        fcp_core::storage::ApiToken {
            id: token_id,
            name: "bravo-token".into(),
            token_hash: fcp_core::storage::ApiToken::hash_secret("fcp_bravo_secret"),
            prefix: "fcp_brav".into(),
            user_id: user_id.clone(),
            tenant_id: b,
            permissions: vec!["device_read".into()],
            expires_at: None,
            created_at: SystemTime::now(),
            last_used_at: None,
            scope: Default::default(),
            revoked_at: None,
            revoked_by: None,
            previous_token_hash: None,
            previous_expires_at: None,
            rotated_at: None,
        },
    )
    .await
    .expect("token");
    ids.insert("/api-tokens", token_id.to_string());
    let emergency = {
        use fcp_core::e911::{EmergencyCallRecord, EmergencyKind, EmergencyStore};
        let call = CallId::new().to_string();
        app.emergency
            .insert_emergency_call(&EmergencyCallRecord {
                id: 0,
                tenant_id: b,
                call_id: call.clone(),
                sip_call_id: Some("bravo@10.77.0.9".into()),
                caller_uri: format!("sip:{user}@{REALM}"),
                caller_username: Some(user.into()),
                dialed_number: "911".into(),
                kind: EmergencyKind::Live,
                callback_number: Some("+15185550999".into()),
                location: None,
                trunk_name: None,
                trunk_id: None,
                outcome: "placed".into(),
                placed_at: SystemTime::now(),
                notified: false,
                sip_status: None,
                answered_at: None,
                ended_at: None,
                delivery: None,
                location_structured: None,
                geolocation_error: None,
            })
            .await
            .expect("emergency call");
        call
    };
    {
        use fcp_core::e911::notify::*;
        use fcp_core::e911::{EmergencyKind, EmergencyStore};
        let notice = EmergencyNotice {
            tenant_id: b,
            call_id: emergency.clone(),
            kind: EmergencyKind::Live,
            dialed: "911".into(),
            caller: format!("sip:{user}@{REALM}"),
            caller_name: Some(user.into()),
            callback_number: Some("+15185550999".into()),
            location_summary: Some("Bravo site: 1 Bravo Way".into()),
            location_source: None,
            client_address: None,
            trunk_name: None,
            location_id: None,
            placed_at: SystemTime::now(),
        };
        let row = EmergencyNotification::first(
            b,
            None,
            emergency.clone(),
            NotifyContact::new(ContactKind::Email, "guard@bravo.example"),
            notice,
        );
        app.emergency
            .insert_emergency_notification(&row)
            .await
            .expect("notification");
    }
    ids.insert("/emergency/calls", emergency);
    for (path, body) in [
        (
            format!("/api/v1/users/{user}/calling"),
            json!({"dnd": true}),
        ),
        (
            format!("/api/v1/presence/{user}@{REALM}/policy"),
            json!({"default_allow": false, "allow_list": ["sip:bravo-friend@bravo.example"], "block_list": []}),
        ),
    ] {
        let res = app
            .send(
                Method::PUT,
                &path,
                &[(AUTH_HEADER, BEARER), ("x-fcp-tenant-id", b_hdr.as_str())],
                Some(body),
            )
            .await;
        assert!(res.status.is_success(), "seed {path}: {}", res.text);
    }
    // B's live room, answered by the stand-in conference server.
    ids.insert("/conferences/live", "2800".into());
    ids.insert("/conferences/live/:room/video/pin", "p-bravo".into());
    ids.insert("/conferences/live/:room/video/spotlight", "p-bravo".into());
    ids.insert("/conferences/live/:room/participants", "p-bravo".into());
    ids.insert(
        "/conferences/live/:room/participants/:pid/video",
        "off".into(),
    );

    let (call_id, sip_call_id) = app.seed_cdr_full(b, Some(30_000), None).await;
    ids.insert("/cdrs", call_id.to_string());
    ids.insert("/flow-traces", call_id.to_string());
    ids.insert("/calls", call_id.to_string());
    // A slot of B's lot below; the calls in it are held by a call manager,
    // which this router has none of (503).
    ids.insert("/parking/calls", "880".to_string());
    app.seed_sip_trace(&call_id.to_string(), &sip_call_id, b, "inbound", "INVITE")
        .await;
    let recording = register_recording(app, b, "2800", "node-b", true).await;
    ids.insert("/recordings", recording.id.to_string());
    ids.insert("/tenants", b.to_string());

    let aor = format!("{user}@{REALM}");
    ids.insert("/registrations", aor.clone());
    ids.insert("/presence", aor);

    // What would show B's data: its ids and names, not the platform's
    // firmware image or the made-up names filling a parameter — nor a
    // parking slot's three digits, which any timestamp may contain.
    let mut secrets: BTreeSet<String> = ids
        .iter()
        .filter(|(k, _)| {
            !matches!(
                **k,
                "/firmware"
                    | "/flows/:id/versions"
                    | "/voicemail/mailboxes/:id/greetings"
                    | "/webhooks/:id/deliveries"
                    | "/presence/:aor/watchers"
                    | "/conferences/live"
                    | "/conferences/live/:room/video/pin"
                    | "/conferences/live/:room/video/spotlight"
                    | "/conferences/live/:room/participants"
                    | "/conferences/live/:room/participants/:pid/video"
                    | "/parking/calls"
            )
        })
        .map(|(_, v)| v.clone())
        .collect();
    secrets.insert(b.to_string());
    secrets.insert(user_id);
    secrets.insert("sip:bravo-friend@bravo.example".into());
    secrets.insert("guard@bravo.example".into());
    Seeded { ids, secrets }
}

/// The routes the cross-tenant probe does not call, and why.
fn not_cross_tenant(method: &str, path: &str) -> Option<&'static str> {
    if path.starts_with("/me/") || path.starts_with("/auth/") {
        return Some("the caller's own; a /me route names the caller's objects");
    }
    if path.starts_with("/provisioning/redirection/") {
        return Some("a redirection service by name: the caller's own tenant's account");
    }
    if path == "/config-templates/library/:vendor" {
        return Some("the built-in starters by vendor, copied into the caller's tenant");
    }
    if path.starts_with("/queues/") {
        return Some("the runtime queue manager's queues by name; seeded only for tenant A");
    }
    if path.starts_with("/system/backups/") {
        return Some("the platform's backups (docs/SCHEDULED_BACKUPS.md): no tenant's");
    }
    if path.starts_with("/system/sign-in-security/") {
        return Some(
            "the platform's sign-in security (docs/SIGN_IN_SECURITY.md): addresses and rules, no tenant's",
        );
    }
    if path.starts_with("/system/pstn/") {
        return Some(
            "the platform's provider accounts (docs/CLOUD_PSTN_PROVIDERS.md): no tenant's",
        );
    }
    if path.starts_with("/system/settings/") {
        return Some(
            "the platform's settings (docs/CONFIGURATION_IN_DATABASE.md): nodes, keys and changes, no tenant's",
        );
    }
    if path.starts_with("/system/webhooks/") || path.starts_with("/system/lcr-routes/") {
        return Some(
            "the platform's webhooks and least-cost routes (docs/CONFIGURATION_IN_DATABASE.md C9f1): no tenant's",
        );
    }
    if path.starts_with("/system/siprec/") {
        return Some(
            "the platform's SIPREC servers and rules (docs/CONFIGURATION_IN_DATABASE.md C9d3): no tenant's",
        );
    }
    if path.starts_with("/system/push-apps/") {
        return Some(
            "the platform's push apps (docs/CONFIGURATION_IN_DATABASE.md C9e): no tenant's",
        );
    }
    if path.starts_with("/system/speech/providers/") {
        return Some(
            "the platform's speech providers (docs/CONFIGURATION_IN_DATABASE.md C9e): no tenant's",
        );
    }
    if path.starts_with("/system/header-rules/") {
        return Some(
            "the platform's header rules (docs/CONFIGURATION_IN_DATABASE.md C9d): no tenant's",
        );
    }
    if path.starts_with("/system/trunks/") {
        return Some("the platform's trunks (docs/CONFIGURATION_IN_DATABASE.md C9a): no tenant's");
    }
    if path.starts_with("/system/snmp/") {
        return Some("the platform's SNMP destinations and alarms (docs/SNMP.md): no tenant's");
    }
    if path.starts_with("/system/phone-models/") || path.starts_with("/system/config-templates/") {
        return Some(
            "the platform's phone models and templates (docs/PHONE_MODELS.md): no tenant's",
        );
    }
    if path.starts_with("/system/speech/caps/") {
        return Some("a platform provider's default cap, by the provider's name: no tenant's");
    }
    if bound_elsewhere(path) {
        return Some("bound by fcp-admin, not this router");
    }
    let _ = method;
    None
}

/// A route that answers 2xx for any key because what it answers is the
/// caller's own tenant's.
enum PerTenant {
    /// A list under the key, filtered by the caller's tenant: B's key gives
    /// A an empty list (B has rows there, so empty proves the filter).
    FilteredList(&'static str),
    /// Kept per tenant by a key no tenant owns (an AOR): A's write lands in
    /// A's namespace, and B's view of the key is compared afterwards.
    Namespaced,
}

fn per_tenant_answer(template: &str) -> Option<PerTenant> {
    match template {
        "/emergency/calls/:call_id/notifications" => Some(PerTenant::FilteredList("data")),
        "/calls/:call_id/sip-messages" => Some(PerTenant::FilteredList("messages")),
        "/presence/:aor/policy" | "/presence/:aor/pres-rules" => Some(PerTenant::Namespaced),
        _ => None,
    }
}

/// docs/DEEP_TESTING.md D3: tenant A's administrator, with tenant B's ids,
/// reaches nothing of B's.
#[tokio::test]
async fn no_route_reaches_another_tenants_objects() {
    let (conference_url, upstream) = mock_conference_server().await;
    // Private webhook targets, so B's webhook needs no DNS.
    let Some(app) =
        App::build_with(DeploymentMode::default(), Some(conference_url), true, None).await
    else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping PostgreSQL API handler test");
        return;
    };
    let firmware = tempfile::tempdir().unwrap();
    let app = app.with_firmware(firmware.path());
    let seeded = seed_tenant_b(&app).await;
    app.create_user_with_role("alpha-admin", "tenant_admin")
        .await;
    let jwt = session(&app, "alpha-admin").await;
    let b = app.tenant_b.to_string();
    let b_hdr = [("x-fcp-tenant-id", b.as_str())];

    let mut wrong: Vec<String> = Vec::new();
    let mut unresolved: Vec<String> = Vec::new();
    let mut called = 0usize;

    // The lists first, asked for B by the platform's header, while A's own
    // records (its audit log) hold nothing of B's.
    for (m, template, _) in ROUTES {
        if *m != "GET" || template.contains(':') || not_cross_tenant(m, template).is_some() {
            continue;
        }
        let url = format!("/api/v1{template}");
        called += 1;
        match probe(&app, &jwt, Method::GET, &url, &b_hdr, None).await {
            Err(panic) => wrong.push(format!("{m} {template}: {panic}")),
            Ok(res) => {
                if res.status.is_server_error() && res.status != StatusCode::SERVICE_UNAVAILABLE {
                    wrong.push(format!("{m} {template} answered {}", res.status));
                }
                let leaked: Vec<&String> = seeded
                    .secrets
                    .iter()
                    .filter(|s| res.text.contains(s.as_str()))
                    .collect();
                if !leaked.is_empty() {
                    wrong.push(format!(
                        "{m} {template} with B's tenant header shows B's {leaked:?}"
                    ));
                }
            }
        }
    }

    // B's objects as B sees them, to compare after the probe.
    let mut before: BTreeMap<String, Value> = BTreeMap::new();
    for (m, template, _) in ROUTES {
        if *m != "GET" || not_cross_tenant(m, template).is_some() || !template.contains(':') {
            continue;
        }
        let Some(path) = concrete(template, |p| seeded.ids.get(p).cloned()) else {
            continue;
        };
        let url = format!("/api/v1{path}");
        match probe(&app, ADMIN_TOKEN, Method::GET, &url, &b_hdr, None).await {
            Err(panic) => wrong.push(format!("B's own GET {template}: {panic}")),
            Ok(res) => {
                let json = res
                    .headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|c| c.to_str().ok())
                    .is_some_and(|c| c.starts_with("application/json"));
                if res.status.is_success() && json {
                    before.insert(url, res.body);
                }
            }
        }
    }

    for (m, template, _) in ROUTES {
        if !template.contains(':') || not_cross_tenant(m, template).is_some() {
            continue;
        }
        let method = method_of(m);
        let Some(path) = concrete(template, |p| seeded.ids.get(p).cloned()) else {
            unresolved.push(format!("{m} {template}"));
            continue;
        };
        let url = format!("/api/v1{path}");
        // A write carries B's own object, so a handler that checks the body
        // before the tenant is still reached.
        let body = match method {
            Method::PUT | Method::PATCH => {
                Some(before.get(&url).cloned().unwrap_or_else(|| json!({})))
            }
            Method::POST => Some(json!({})),
            _ => None,
        };
        called += 1;
        if template.starts_with("/conferences/live/") {
            // The conference server scopes its rooms by the tenant the API
            // names; the API must name the caller's, whatever the request
            // says.
            upstream.lock().unwrap().clear();
            let _ = probe(&app, &jwt, method, &url, &b_hdr, body).await;
            let forwarded: Vec<Option<String>> = upstream
                .lock()
                .unwrap()
                .iter()
                .map(|u| u.tenant.clone())
                .collect();
            let a = app.tenant_a.to_string();
            if forwarded.iter().any(|t| t.as_deref() != Some(a.as_str())) {
                wrong.push(format!(
                    "{m} {template} reached the conference server as {forwarded:?}, not tenant A"
                ));
            }
            continue;
        }
        let res = match probe(&app, &jwt, method, &url, &[], body.clone()).await {
            Ok(res) => res,
            Err(panic) => {
                wrong.push(format!("{m} {template}: {panic}"));
                continue;
            }
        };
        // What B's id in the path or B's object in the body brought along
        // is not a leak.
        let sent = body.as_ref().map(Value::to_string).unwrap_or_default();
        let leaked: Vec<&String> = seeded
            .secrets
            .iter()
            .filter(|s| {
                !url.contains(urlencode(s).as_str())
                    && !sent.contains(s.as_str())
                    && res.text.contains(s.as_str())
            })
            .collect();
        let fine = match res.status {
            // Not configured here: no call manager, no TTS.
            StatusCode::SERVICE_UNAVAILABLE => true,
            s if s.is_server_error() => false,
            s if s.is_success() => match per_tenant_answer(template) {
                Some(PerTenant::FilteredList(field)) => {
                    res.body[field].as_array().is_some_and(|a| a.is_empty())
                }
                // B's view of the same key is compared below.
                Some(PerTenant::Namespaced) => leaked.is_empty(),
                None => false,
            },
            _ => true,
        };
        if !fine {
            wrong.push(format!(
                "{m} {template} with B's ids answered {}: {}",
                res.status,
                res.text.chars().take(200).collect::<String>()
            ));
        }
    }

    // And B's objects are as they were.
    for (url, was) in &before {
        let now = probe(&app, ADMIN_TOKEN, Method::GET, url, &b_hdr, None)
            .await
            .map(|r| r.body)
            .unwrap_or(Value::Null);
        if &now != was {
            wrong.push(format!(
                "{url} changed under tenant A's probe:\n  was {was}\n  now {now}"
            ));
        }
    }

    assert!(called > 150, "probed only {called} routes");
    assert!(
        wrong.is_empty() && unresolved.is_empty(),
        "routes naming an object tenant B was not seeded with: {unresolved:#?}\n\
         {} of {called} probes reached tenant B or failed:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    app.finish().await;
}

/// A platform administrator signed in works in the tenant they pick
/// (`docs/TENANT_SCOPE.md` §3.1): with tenant B's header, their session
/// answers every read as the static token does with it — B's lists show
/// B's objects, B's objects open — and without it, their own tenant. A
/// tenant administrator's header changes nothing (the probe above).
#[tokio::test]
async fn a_platform_administrator_works_in_the_tenant_picked() {
    let (conference_url, _upstream) = mock_conference_server().await;
    let Some(app) =
        App::build_with(DeploymentMode::default(), Some(conference_url), true, None).await
    else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping PostgreSQL API handler test");
        return;
    };
    let firmware = tempfile::tempdir().unwrap();
    let app = app.with_firmware(firmware.path());
    let seeded = seed_tenant_b(&app).await;
    app.create_user_with_role("platform-admin", "super_admin")
        .await;
    let jwt = session(&app, "platform-admin").await;
    let b = app.tenant_b.to_string();
    let b_hdr = [("x-fcp-tenant-id", b.as_str())];
    let shown = |text: &str| -> BTreeSet<String> {
        seeded
            .secrets
            .iter()
            .filter(|s| text.contains(s.as_str()))
            .cloned()
            .collect()
    };

    let mut wrong: Vec<String> = Vec::new();
    let mut compared = 0usize;
    for (m, template, _) in ROUTES {
        if *m != "GET" || not_cross_tenant(m, template).is_some() || bound_elsewhere(template) {
            continue;
        }
        let Some(path) = concrete(template, |p| seeded.ids.get(p).cloned()) else {
            continue;
        };
        let url = format!("/api/v1{path}");
        let (Ok(platform), Ok(session)) = (
            probe(&app, ADMIN_TOKEN, Method::GET, &url, &b_hdr, None).await,
            probe(&app, &jwt, Method::GET, &url, &b_hdr, None).await,
        ) else {
            wrong.push(format!("GET {template}: a probe panicked"));
            continue;
        };
        compared += 1;
        // The seed's audit rows are written after their requests answer, so
        // a log read twice can straddle one landing. A difference between
        // the two that is real persists; one that settles is the race.
        let (mut platform, mut session) = (platform, session);
        for _ in 0..5 {
            if platform.status == session.status && shown(&platform.text) == shown(&session.text) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let (Ok(p), Ok(s)) = (
                probe(&app, ADMIN_TOKEN, Method::GET, &url, &b_hdr, None).await,
                probe(&app, &jwt, Method::GET, &url, &b_hdr, None).await,
            ) else {
                break;
            };
            (platform, session) = (p, s);
        }
        if platform.status != session.status {
            wrong.push(format!(
                "GET {template}: the static token answered {}, the session {}: {}",
                platform.status,
                session.status,
                session.text.chars().take(200).collect::<String>()
            ));
        } else if shown(&platform.text) != shown(&session.text) {
            wrong.push(format!(
                "GET {template}: the static token shows {:?} of B's, the session {:?}",
                shown(&platform.text),
                shown(&session.text)
            ));
        }
    }
    assert!(compared > 100, "compared only {compared} routes");
    assert!(
        wrong.is_empty(),
        "{} of {compared} reads differ between the static token and a platform \
         administrator's session in tenant B:\n{}",
        wrong.len(),
        wrong.join("\n")
    );

    // Made in the tenant picked; without a pick, in the session's own.
    let made = app
        .send(
            Method::POST,
            "/api/v1/schedules",
            &[(AUTH_HEADER, format!("Bearer {jwt}").as_str()), b_hdr[0]],
            Some(json!({"name": "Picked hours", "timezone": "UTC"})),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["tenant_id"], b.as_str(), "{}", made.text);
    let own = app
        .send(
            Method::GET,
            "/api/v1/schedules",
            &[(AUTH_HEADER, format!("Bearer {jwt}").as_str())],
            None,
        )
        .await;
    assert!(!own.text.contains("Picked hours"), "{}", own.text);
    let unknown = app
        .send(
            Method::GET,
            "/api/v1/schedules",
            &[
                (AUTH_HEADER, format!("Bearer {jwt}").as_str()),
                ("x-fcp-tenant-id", &fcp_core::TenantId::new().to_string()),
            ],
            None,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.text);
    // The default tenant, which has no row until something is set on it,
    // is pickable all the same.
    let default = app
        .send(
            Method::GET,
            "/api/v1/schedules",
            &[
                (AUTH_HEADER, format!("Bearer {jwt}").as_str()),
                ("x-fcp-tenant-id", &fcp_core::TenantId::nil().to_string()),
            ],
            None,
        )
        .await;
    assert_eq!(default.status, StatusCode::OK, "{}", default.text);

    app.finish().await;
}

/// The built-in roles a session can hold, by their wire names.
const ROLES: &[(&str, UserRole)] = &[
    ("super_admin", UserRole::SuperAdmin),
    ("tenant_admin", UserRole::TenantAdmin),
    ("telecom_admin", UserRole::TelecomAdmin),
    ("user_admin", UserRole::UserAdmin),
    ("department_admin", UserRole::DepartmentAdmin),
    ("read_only", UserRole::ReadOnly),
    ("end_user", UserRole::EndUser),
];

/// Routes whose handler asks more of a caller than the table does, and
/// what: the role matrix expects these handlers' own 403 for a role the
/// table lets through.
fn handler_refuses(path: &str, role: UserRole) -> Option<&'static str> {
    match (path, role) {
        ("/tenants/:id/deletion", r) if !r.is_platform_admin() => {
            Some("a tenant's deletion is followed by the platform administrator")
        }
        ("/users/:username/purge", r) if !r.is_platform_admin() => Some(
            "purging before the grace period ends is a platform administrator's (docs/USERS.md)",
        ),
        _ => None,
    }
}

/// docs/DEEP_TESTING.md D3: each role reaches what the permission table
/// gives it and is refused the rest, in each deployment mode.
#[tokio::test]
async fn every_role_reaches_what_the_table_gives_it_in_an_enterprise() {
    role_matrix(DeploymentMode::Enterprise).await;
}

#[tokio::test]
async fn every_role_reaches_what_the_table_gives_it_at_a_service_provider() {
    role_matrix(DeploymentMode::ServiceProvider).await;
}

#[tokio::test]
async fn every_role_reaches_what_the_table_gives_it_at_a_carrier() {
    role_matrix(DeploymentMode::Carrier).await;
}

async fn role_matrix(mode: DeploymentMode) {
    let app = require_app!(mode);
    let mut wrong: Vec<String> = Vec::new();
    let mut called = 0usize;

    for (name, role) in ROLES {
        let username = format!("role-{}", name.replace('_', "-"));
        app.create_user_with_role(&username, name).await;
        let jwt = session(&app, &username).await;
        // What the admin UI is told the role may call (D7a): the table's
        // answer for every route, Open ones included.
        let access = app
            .send_as(&jwt, Method::GET, "/api/v1/auth/access", None)
            .await;
        assert_eq!(access.status, StatusCode::OK, "{}", access.text);
        assert_eq!(
            access.json["admin"],
            json!(*role != UserRole::EndUser),
            "{name}"
        );
        assert_eq!(
            access.json["platform_admin"],
            json!(*role == UserRole::SuperAdmin),
            "{name}"
        );
        let listed: BTreeSet<String> = access.json["routes"]
            .as_array()
            .expect("routes")
            .iter()
            .map(|r| r.as_str().unwrap().to_string())
            .collect();
        for (m, template, gate) in ROUTES {
            let allowed = match gate {
                Gate::Open => true,
                Gate::AnyAdmin => *role != UserRole::EndUser,
                Gate::Needs(p) => roles_have_permission(&[*role], *p, mode),
            };
            if listed.contains(&format!("{m} {template}")) != allowed {
                wrong.push(format!(
                    "{name}: /auth/access {} {m} {template}, which the table {}",
                    if allowed { "leaves out" } else { "lists" },
                    if allowed {
                        "gives the role"
                    } else {
                        "does not"
                    }
                ));
            }
            if *gate == Gate::Open || bound_elsewhere(template) {
                continue;
            }
            // Ids that name nothing: the gate decides before the handler
            // looks, and nothing is changed.
            let path = concrete(template, |_| Some("no-such-thing-0d3".into()))
                .expect("every parameter filled");
            let url = format!("/api/v1{path}");
            let method = method_of(m);
            let body =
                matches!(method, Method::POST | Method::PUT | Method::PATCH).then(|| json!({}));
            called += 1;
            let res = match probe(&app, &jwt, method, &url, &[], body.clone()).await {
                Ok(res) => res,
                Err(panic) => {
                    wrong.push(format!("{name}: {m} {template}: {panic}"));
                    continue;
                }
            };
            let refused = matches!(res.status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED);
            if allowed && refused {
                if handler_refuses(template, *role).is_none() {
                    wrong.push(format!(
                        "{name}: {m} {template} is the role's by the table but answered {}: {}",
                        res.status,
                        res.text.chars().take(160).collect::<String>()
                    ));
                }
            } else if !allowed && res.status != StatusCode::FORBIDDEN {
                wrong.push(format!(
                    "{name}: {m} {template} is not the role's but answered {}",
                    res.status
                ));
            } else if res.status.is_server_error() && res.status != StatusCode::SERVICE_UNAVAILABLE
            {
                wrong.push(format!(
                    "{name}: {m} {template} answered {}: {}",
                    res.status,
                    res.text.chars().take(160).collect::<String>()
                ));
            }
        }
    }

    assert!(called > 1500, "called only {called}");
    assert!(
        wrong.is_empty(),
        "{mode:?}: {} of {called} role checks disagree with the table:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    app.finish().await;
}

// ── Every synced table at a site (docs/DEEP_TESTING_2.md D3) ─────────────

/// Tables a site writes itself and ships up (`docs/HYBRID_CONTROL_PLANE.md`
/// §6): a user's contacts and presence are kept where the user is.
const SITE_OWN_TABLES: &[(&str, &str)] = &[
    (
        "personal_contacts",
        "a user's contacts, written at the site and shipped up",
    ),
    (
        "presence_statuses",
        "a user's own statuses, written at the site and shipped up",
    ),
    (
        "user_presence",
        "the status a user chose, written at the site and shipped up",
    ),
];

/// Synced tables no route writes, with why: the probe cannot show a site
/// refusing what nothing at the cloud's API writes either.
const WRITTEN_BY_NO_ROUTE: &[(&str, &str)] = &[(
    "site_speech_caps",
    "kept by the cloud's speech sweep, never by a route",
)];

/// Routes a site runs itself though they touch a synced row, with why.
const SITE_OWN_ROUTES: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/users/:username/unlock",
        "a lock is counted where the sign-in lands, and lifted there",
    ),
    (
        "PUT",
        "/me/calling",
        "a user's calling settings ship up and the newer copy wins (#623)",
    ),
    (
        "PUT",
        "/me/profile",
        "a user's profile ships up and the newer copy wins (#623)",
    ),
    (
        "DELETE",
        "/me/profile/avatar",
        "a picture is kept where its file is, never overwritten by the cloud (#623)",
    ),
];

/// Writes at a site known to change a synced row, by the issue that
/// deals with them. Each must still do so: fixed, its entry goes.
const KNOWN_SITE_WRITES: &[(&str, &str, u32)] = &[];

/// A body for another object like the seeded one: the names it must not
/// share made different.
fn another_like(body: &Value) -> Value {
    match body {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let v = match (k.as_str(), v) {
                        (
                            "username" | "name" | "display_name" | "title" | "slug",
                            Value::String(s),
                        ) => Value::String(format!("{s}-again")),
                        ("mac_address", Value::String(s)) => {
                            Value::String(format!("{}FE", &s[..s.len().saturating_sub(2)]))
                        }
                        _ => v.clone(),
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The journal's position now.
async fn journal_seq(app: &App) -> i64 {
    sqlx::query_scalar::<_, Option<i64>>("SELECT MAX(seq) FROM sync_journal")
        .fetch_one(app.storage.pool())
        .await
        .unwrap()
        .unwrap_or(0)
}

/// The synced tables journaled since `seq`.
async fn journaled_since(app: &App, seq: i64) -> BTreeSet<String> {
    sqlx::query_scalar::<_, String>("SELECT DISTINCT table_name FROM sync_journal WHERE seq > $1")
        .bind(seq)
        .fetch_all(app.storage.pool())
        .await
        .unwrap()
        .into_iter()
        .collect()
}

/// Every write route of `ROUTES` this probe sends, in order: changes
/// before deletes, so each reaches the objects it names.
fn site_probe_routes() -> Vec<(&'static str, &'static str)> {
    let mut routes: Vec<(&'static str, &'static str)> = ROUTES
        .iter()
        .filter(|(m, t, _)| !matches!(*m, "GET" | "HEAD" | "OPTIONS") && !bound_elsewhere(t))
        .map(|(m, t, _)| (*m, *t))
        .collect();
    // Deletes last, the deepest first: a rate before its plan.
    routes.sort_by_key(|(m, t)| (*m == "DELETE", std::cmp::Reverse(t.matches('/').count())));
    routes
}

/// Bodies for the writes whose object the seed has no body for, and
/// whose GET is not what PUT takes.
fn site_probe_body(method: &str, template: &str) -> Option<Value> {
    let destination = json!({"name": "bravo-nms", "host": "192.0.2.50"});
    let relay = json!({"host": "smtp.bravo.test", "from_address": "pbx@bravo.test"});
    Some(match (method, template) {
        ("PUT", "/branding") => json!({"app_name": "Bravo"}),
        ("PUT", "/email/relay" | "/system/email/relay") => relay,
        ("PUT", "/account-codes/policy") => json!({"cmc": {"digits": 4}, "fac": {"digits": 4}}),
        ("PUT", "/dial-plan") => json!({"numbering": "tenant"}),
        (
            "POST" | "PUT",
            "/sites/:id/snmp/destinations"
            | "/sites/:id/snmp/destinations/:destination"
            | "/system/snmp/destinations"
            | "/system/snmp/destinations/:id",
        ) => destination,
        _ => return None,
    })
}

/// Send each write route to `app` as tenant B, and what each journaled.
async fn site_probe_run(
    app: &App,
    seeded: &Seeded,
    bravo: &str,
    unresolved: &mut Vec<String>,
) -> Vec<(&'static str, &'static str, Response, BTreeSet<String>)> {
    let b = app.tenant_b.to_string();
    let bodies = SEED_BODIES.lock().unwrap().clone();
    let mut out = Vec::new();
    for (m, template) in site_probe_routes() {
        // A route naming nothing seeded is still sent: a site must refuse
        // it before looking.
        if concrete(template, |p| seeded.ids.get(p).cloned()).is_none() {
            unresolved.push(format!("{m} {template}"));
        }
        let Some(path) = concrete(template, |p| {
            Some(
                seeded
                    .ids
                    .get(p)
                    .cloned()
                    .unwrap_or_else(|| "none-such".into()),
            )
        }) else {
            continue;
        };
        let url = format!("/api/v1{path}");
        let method = method_of(m);
        let body = match method {
            _ if site_probe_body(m, template).is_some() => site_probe_body(m, template),
            Method::PUT | Method::PATCH => {
                let read = probe(
                    app,
                    ADMIN_TOKEN,
                    Method::GET,
                    &url,
                    &[("x-fcp-tenant-id", b.as_str())],
                    None,
                )
                .await
                .ok()
                .filter(|r| r.status.is_success())
                .map(|r| r.body);
                Some(read.unwrap_or_else(|| json!({})))
            }
            Method::POST => Some(
                bodies
                    .get(&url)
                    .map(another_like)
                    .unwrap_or_else(|| json!({})),
            ),
            _ => None,
        };
        let (token, extra): (&str, Vec<(&str, &str)>) = if template.starts_with("/me") {
            (bravo, vec![])
        } else {
            (ADMIN_TOKEN, vec![("x-fcp-tenant-id", b.as_str())])
        };
        let seq = journal_seq(app).await;
        let res = match probe(app, token, method, &url, &extra, body).await {
            Ok(res) => res,
            Err(panic) => Response::panicked(panic),
        };
        let tables = journaled_since(app, seq).await;
        out.push((m, template, res, tables));
    }
    out
}

/// docs/DEEP_TESTING_2.md D3: every write that changes a synced table at
/// the cloud is refused at a site, and nothing a site's API does changes a
/// synced table but the site's own. Generated from `ROUTES` and the
/// journal the tables' triggers write, so a new synced table or a new
/// route writing one is probed the day it is added.
#[tokio::test]
async fn a_site_refuses_every_write_to_what_the_cloud_syncs() {
    let mut runs = Vec::new();
    for site in [false, true] {
        let (conference_url, _upstream) = mock_conference_server().await;
        let Some(app) =
            App::build_with(DeploymentMode::default(), Some(conference_url), true, None).await
        else {
            eprintln!("FCP_TEST_DATABASE_URL not set; skipping PostgreSQL API handler test");
            return;
        };
        let firmware = tempfile::tempdir().unwrap();
        let mut app = app.with_firmware(firmware.path());
        let seeded = seed_tenant_b(&app).await;
        let bravo = session(&app, "bravo-user").await;
        if site {
            // The same deployment, now a site of a cloud: seeded as the
            // link would have left it.
            let state = app
                .state
                .clone()
                .with_managed_by(Some("https://cloud.test".to_string()));
            let config = ApiConfig {
                firmware: fcp_core::ApiFirmwareConfig {
                    directory: Some(firmware.path().to_string_lossy().into_owned()),
                    max_image_mb: 1,
                    s3: None,
                },
                ..test_api_config()
            };
            app.router = create_router(state, &config);
        }
        let mut unresolved = Vec::new();
        let run = site_probe_run(&app, &seeded, &bravo, &mut unresolved).await;
        app.finish().await;
        runs.push((run, unresolved));
    }
    let (site_run, unresolved) = runs.pop().unwrap();
    let (cloud_run, _) = runs.pop().unwrap();

    let own: BTreeSet<&str> = SITE_OWN_TABLES.iter().map(|(t, _)| *t).collect();
    let synced = |tables: &BTreeSet<String>| -> BTreeSet<String> {
        tables
            .iter()
            .filter(|t| !own.contains(t.as_str()))
            .cloned()
            .collect()
    };
    let mut wrong: Vec<String> = Vec::new();

    // Which routes write which tables, as the cloud's API does it.
    let mut writes: BTreeMap<(&str, &str), BTreeSet<String>> = BTreeMap::new();
    let mut exercised: BTreeSet<String> = BTreeSet::new();
    for (m, t, res, tables) in &cloud_run {
        if std::env::var("FCP_SITE_PROBE_DEBUG").is_ok_and(|d| t.contains(d.as_str())) {
            eprintln!(
                "cloud {m} {t}: {} {}",
                res.status,
                res.text.chars().take(200).collect::<String>()
            );
        }
        let tables = synced(tables);
        exercised.extend(tables.iter().cloned());
        if !tables.is_empty() {
            writes.insert((m, t), tables);
        }
    }

    let own_routes: BTreeSet<(&str, &str)> =
        SITE_OWN_ROUTES.iter().map(|(m, t, _)| (*m, *t)).collect();
    let known: BTreeMap<(&str, &str), u32> = KNOWN_SITE_WRITES
        .iter()
        .map(|(m, t, i)| ((*m, *t), *i))
        .collect();
    for (m, t, res, tables) in &site_run {
        let tables = synced(tables);
        if own_routes.contains(&(*m, *t)) {
            continue;
        }
        if let Some(issue) = known.get(&(*m, *t)) {
            if tables.is_empty() {
                wrong.push(format!(
                    "{m} {t} no longer writes at a site: #{issue} is fixed, take it out of KNOWN_SITE_WRITES"
                ));
            }
            continue;
        }
        if !tables.is_empty() {
            wrong.push(format!(
                "{m} {t} at a site changed {tables:?} ({}: {})",
                res.status,
                res.text.chars().take(160).collect::<String>()
            ));
        } else if let Some(at_cloud) = writes.get(&(*m, *t)) {
            let refused =
                res.status == StatusCode::FORBIDDEN && res.text.contains("managed by the cloud");
            if !refused {
                wrong.push(format!(
                    "{m} {t} writes {at_cloud:?} at the cloud but a site answers {}: {}",
                    res.status,
                    res.text.chars().take(160).collect::<String>()
                ));
            }
        }
    }

    // Every synced table is shown refused, or said why it cannot be.
    let excused: BTreeMap<&str, &str> = WRITTEN_BY_NO_ROUTE.iter().copied().collect();
    for table in fcp_core::sync::SYNC_TABLES {
        let reached = exercised.contains(*table);
        match (reached, own.contains(table), excused.get(table)) {
            (true, _, Some(why)) => wrong.push(format!(
                "{table} is excused (\"{why}\") but {} writes it",
                writes
                    .iter()
                    .find(|(_, ts)| ts.contains(*table))
                    .map(|((m, t), _)| format!("{m} {t}"))
                    .unwrap_or_default()
            )),
            (false, false, None) => wrong.push(format!(
                "no route the probe sent wrote {table}: seed what it needs, or say in WRITTEN_BY_NO_ROUTE why no route can"
            )),
            _ => {}
        }
    }

    eprintln!(
        "site probe: {} write routes, {} write synced tables at the cloud, {} tables reached",
        cloud_run.len(),
        writes.len(),
        exercised.len()
    );
    // Sent to an object nothing was seeded as, a write proves only that a
    // site refuses before looking; the tables check above says whether
    // every synced table was still reached.
    eprintln!(
        "site probe: {} routes named an id nothing was seeded as: {unresolved:?}",
        unresolved.len()
    );
    assert!(
        wrong.is_empty(),
        "{} disagreements:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

// ── Every secret, every response (docs/DEEP_TESTING_2.md D3) ─────────────

/// A value no response may show: `d3-secret-<n>-` then filler, long enough
/// for any token's minimum length.
fn secret_marker(n: usize) -> String {
    format!("d3-secret-{n:04}-Vq8ZkW3pLm2NxR7tYb5HcJ9sDf4Ga6")
}

/// `value` with every string in it made a marker, keeping its shape: a
/// sealed JSON document stays one its reader can parse.
fn marked(value: &str, next: &mut dyn FnMut() -> String) -> String {
    fn walk(v: &mut Value, next: &mut dyn FnMut() -> String) {
        match v {
            Value::String(s) => *s = next(),
            Value::Array(a) => a.iter_mut().for_each(|v| walk(v, next)),
            // A tag says which shape the rest is, and is no secret.
            Value::Object(o) => o
                .iter_mut()
                .filter(|(k, _)| !matches!(k.as_str(), "kind" | "type" | "provider" | "service"))
                .for_each(|(_, v)| walk(v, next)),
            _ => {}
        }
    }
    match serde_json::from_str::<Value>(value) {
        Ok(mut v @ (Value::Object(_) | Value::Array(_) | Value::String(_))) => {
            walk(&mut v, next);
            v.to_string()
        }
        _ => next(),
    }
}

/// Where a secret is shown by design, and the permission a reader needs
/// for it (none: whoever the route lets in).
const SHOWN_BY_DESIGN: &[(&str, &str, Option<Permission>, &str)] = &[
    (
        "/provisioning/key",
        "provisioning_keys.key_sealed",
        None,
        "the tenant's provisioning URL, which its administrator sees again (docs/PROVISIONING.md §1)",
    ),
    (
        "/me/conferences",
        "conference_meetings.",
        None,
        "a meeting's PINs, to the meeting's owner, who hosts it",
    ),
    (
        "/conferences/meetings",
        "conference_meetings.",
        Some(Permission::ConferenceManage),
        "a meeting's PINs, to whoever may set them",
    ),
    (
        "/conferences/meetings/:id",
        "conference_meetings.",
        Some(Permission::ConferenceManage),
        "a meeting's PINs, to whoever may set them",
    ),
];

/// Every secret setting the store keeps, of every service, set to a
/// marker by the API at its own layer. What could not be set, with the
/// API's answer.
async fn mark_secret_settings(app: &App, markers: &mut BTreeMap<String, String>) -> Vec<String> {
    use fcp_settings::catalog::{Apply, Scope};
    let mut not_set = Vec::new();
    let mut done: BTreeSet<String> = BTreeSet::new();
    for service in fcp_settings::services() {
        let mut settings = service.settings().expect("the catalog");
        // The admin's token first: every other [api] setting needs it set.
        settings.sort_by_key(|s| s.key != "api.auth_token");
        for setting in settings.iter().filter(|s| s.secret) {
            // Bootstrap is the node's file and content its own table's
            // rows (the column pass reaches those); an entry of a list of
            // tables is stored as the whole list.
            if matches!(setting.apply, Apply::Bootstrap | Apply::Content(_))
                || setting.key.contains("[]")
                || setting.key.contains('*')
            {
                continue;
            }
            let platform = matches!(setting.scope, Some(Scope::Platform));
            if platform && !done.insert(setting.key.clone()) {
                continue;
            }
            let marker = secret_marker(markers.len());
            let value = if setting.kind.starts_with("list of") {
                json!([marker])
            } else {
                json!(marker)
            };
            let change = |key: &str, value: Value| {
                if platform {
                    json!({"layer": "platform", "key": key, "value": value})
                } else {
                    json!({"layer": "service", "service": service.kind, "key": key, "value": value})
                }
            };
            let mut changes = vec![change(&setting.key, value)];
            let mut answer = String::new();
            for _ in 0..3 {
                let res = app
                    .admin(
                        Method::PUT,
                        "/api/v1/system/settings",
                        Some(json!({ "changes": changes })),
                    )
                    .await;
                if res.status.is_success() {
                    answer.clear();
                    break;
                }
                answer = res.text.chars().take(200).collect();
                // Another name for a platform setting set under its own.
                if res.text.contains("one setting read by every service") {
                    answer.clear();
                    break;
                }
                // A lifeline is typed back.
                if res.text.contains("lifeline") || res.text.contains("so type") {
                    let first = changes[0].clone();
                    changes[0]["confirm"] = first["value"].clone();
                    continue;
                }
                // A section the service needs whole: the field it names,
                // beside the secret.
                let Some(field) = answer
                    .split("missing field `")
                    .nth(1)
                    .and_then(|r| r.split('`').next())
                else {
                    break;
                };
                let parent = setting.key.rsplit_once('.').map(|(p, _)| p).unwrap_or("");
                changes.push(change(&format!("{parent}.{field}"), json!("d3-filler")));
            }
            if answer.is_empty() {
                markers
                    .entry(marker)
                    .or_insert_with(|| format!("setting {}:{}", service.kind, setting.key));
            } else {
                not_set.push(format!("{}:{} — {answer}", service.kind, setting.key));
            }
        }
    }
    not_set
}

/// Rows for the sealed tables the seed leaves empty: made by flows (TOTP
/// enrolment, an erasure, a vendor's account) the seed does not run.
/// Their secrets are placeholders the column pass replaces.
async fn seed_secret_rows(app: &App, seeded: &Seeded) {
    let b = app.tenant_b.to_string();
    let user = seeded.ids["/users/by-id"].clone();
    let meeting = seeded.ids["/conferences/meetings"].clone();
    let rows: [(&str, Vec<String>); 6] = [
        ("INSERT INTO user_totp (id, tenant_id, secret) VALUES ($1, $2, 'x')", vec![user, b.clone()]),
        (
            "INSERT INTO provisioning_keys (id, key_hash, key_sealed) VALUES ($1, 'd3-hash', 'x') ON CONFLICT DO NOTHING",
            vec![b.clone()],
        ),
        (
            "INSERT INTO redirection_accounts (id, tenant_id, service, key_id, secret_sealed) VALUES ('d3-rps', $1, 'yealink_rps', 'd3-key', 'x')",
            vec![b.clone()],
        ),
        (
            "INSERT INTO webinar_rtmp_destinations (id, tenant_id, url, key_sealed) VALUES ($1, $2, 'rtmp://192.0.2.9/live', 'x')",
            vec![meeting, b.clone()],
        ),
        (
            "INSERT INTO subject_pseudonym_keys (id, secret) VALUES ($1, 'x') ON CONFLICT DO NOTHING",
            vec![b.clone()],
        ),
        (
            "INSERT INTO email_relays (id, tenant_id, host, port, security, username, password, from_address) \
             VALUES ('d3-relay', $1, 'smtp.bravo.test', 587, 'starttls', 'bravo', 'x', 'pbx@bravo.test') ON CONFLICT DO NOTHING",
            vec![b],
        ),
    ];
    // Backup destinations through their API, one of each kind that keeps
    // a secret beside the repository's own password.
    let schedule = json!({ "time_of_day": "02:30" });
    let keep = json!({ "daily": 7, "weekly": 4, "monthly": 6 });
    for (name, target) in [
        (
            "d3 sftp",
            json!({"type": "sftp", "host": "192.0.2.20", "user": "fcp", "path": "/srv",
                           "private_key": "-----BEGIN OPENSSH PRIVATE KEY-----\nx\n-----END OPENSSH PRIVATE KEY-----\n"}),
        ),
        (
            "d3 s3",
            json!({"type": "s3", "endpoint": "https://192.0.2.21", "bucket": "b",
                         "access_key_id": "AKIAD3", "secret_access_key": "x"}),
        ),
        (
            "d3 rest",
            json!({"type": "rest", "url": "https://192.0.2.22/", "username": "fcp", "password": "x"}),
        ),
        (
            "d3 rclone",
            json!({"type": "rclone", "remote": "d3:fcp", "config": "[d3]\ntype = local\n"}),
        ),
    ] {
        let made = app
            .admin(
                Method::POST,
                "/api/v1/system/backups/destinations",
                Some(json!({"name": name, "target": target, "schedule": schedule, "keep": keep})),
            )
            .await;
        assert_eq!(made.status, StatusCode::CREATED, "{name}: {}", made.text);
    }
    for (sql, binds) in rows {
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for v in binds {
            q = q.bind(v);
        }
        q.execute(app.storage.pool())
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
}

/// Whether `body` holds a sealed value: the prefix and the cipher text
/// after it, not a description that names the prefix.
fn shows_sealed(body: &str) -> bool {
    body.match_indices(fcp_crypto::SEALED_PREFIX).any(|(i, p)| {
        body[i + p.len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_' | '-'))
            .count()
            >= 16
    })
}

/// Every row of every sealed column given markers, sealed with the app's
/// own key. The columns empty here, which the probe proves nothing of.
async fn mark_sealed_columns(app: &App, markers: &mut BTreeMap<String, String>) -> Vec<String> {
    let status = app
        .admin(Method::GET, "/api/v1/system/encryption", None)
        .await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.text);
    let columns: Vec<String> = status.json["sealed_columns"]
        .as_array()
        .expect("the sealed columns")
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect();
    assert!(columns.len() > 20, "only {columns:?}");
    let keys = app
        .state
        .storage
        .as_ref()
        .and_then(|s| s.encryption_store().cloned())
        .expect("encryption at rest");
    let pool = app.storage.pool();
    let mut empty = Vec::new();
    for name in columns {
        let (table, rest) = name.split_once('.').expect("table.column");
        let (column, field) = match rest.split_once("->>") {
            Some((c, f)) => (c, Some(f)),
            None => (rest, None),
        };
        let read = match field {
            Some(f) => format!(
                "SELECT ctid::text, ({column}::jsonb)->>'{f}' FROM {table} WHERE ({column}::jsonb)->>'{f}' IS NOT NULL"
            ),
            None => format!("SELECT ctid::text, {column}::text FROM {table} WHERE {column} IS NOT NULL"),
        };
        let rows: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(read))
            .fetch_all(pool)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        // A table with rows whose column is empty: every row given one,
        // a state the API makes too (a trunk with a password, a meeting
        // with PINs).
        let rows = if rows.is_empty() {
            sqlx::query_as::<_, (String, String)>(sqlx::AssertSqlSafe(format!(
                "SELECT ctid::text, '' FROM {table}"
            )))
            .fetch_all(pool)
            .await
            .unwrap()
        } else {
            rows
        };
        if rows.is_empty() {
            empty.push(name.clone());
            continue;
        }
        let jsonb: bool = sqlx::query_scalar(
            "SELECT data_type = 'jsonb' FROM information_schema.columns WHERE table_name = $1 AND column_name = $2",
        )
        .bind(table)
        .bind(column)
        .fetch_one(pool)
        .await
        .unwrap();
        for (ctid, sealed) in rows {
            let opened = keys.open_secret(&sealed).await.unwrap_or(sealed);
            let mut next = || {
                let m = secret_marker(markers.len());
                markers.insert(m.clone(), name.clone());
                m
            };
            let value = keys.seal_secret(&marked(&opened, &mut next)).await.unwrap();
            let write = match (field, jsonb) {
                (Some(f), true) => format!(
                    "UPDATE {table} SET {column} = jsonb_set({column}, '{{{f}}}', to_jsonb($1::text)) WHERE ctid = $2::tid"
                ),
                (Some(f), false) => format!(
                    "UPDATE {table} SET {column} = jsonb_set({column}::jsonb, '{{{f}}}', to_jsonb($1::text))::text WHERE ctid = $2::tid"
                ),
                (None, _) => format!("UPDATE {table} SET {column} = $1 WHERE ctid = $2::tid"),
            };
            sqlx::query(sqlx::AssertSqlSafe(write))
                .bind(value)
                .bind(ctid)
                .execute(pool)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
    empty
}

/// docs/DEEP_TESTING_2.md D3: no GET route, as any role or the platform,
/// shows a secret. Every sealed column the storage layer lists and every
/// setting the catalog marks secret holds a marker, so a new one is
/// probed the day it is added.
#[tokio::test]
async fn no_response_shows_a_secret() {
    let (conference_url, _upstream) = mock_conference_server().await;
    let Some(app) = App::build_encrypted(Some(conference_url)).await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping PostgreSQL API handler test");
        return;
    };
    let firmware = tempfile::tempdir().unwrap();
    let app = app.with_firmware(firmware.path());
    let seeded = seed_tenant_b(&app).await;

    // A user of each role in tenant B, reading B's objects.
    // Each reader, and the role their permissions are (the platform's
    // token holds every one).
    let mut readers: Vec<(String, String, UserRole)> =
        vec![("platform".into(), ADMIN_TOKEN.into(), UserRole::SuperAdmin)];
    for (name, role) in ROLES {
        let username = format!("bravo-{}", name.replace('_', "-"));
        make_in_b(
            &app,
            "/api/v1/users",
            json!({"username": username, "password": PASSWORD, "role": name, "tenant_id": app.tenant_b}),
            "id",
        )
        .await;
        readers.push((name.to_string(), session(&app, &username).await, *role));
    }
    readers.push((
        "bravo-user".into(),
        session(&app, "bravo-user").await,
        UserRole::EndUser,
    ));

    seed_secret_rows(&app, &seeded).await;
    let mut markers: BTreeMap<String, String> = BTreeMap::new();
    let not_set = mark_secret_settings(&app, &mut markers).await;
    let empty = mark_sealed_columns(&app, &mut markers).await;

    // The control: the one place a secret may be read, the platform's
    // export asked for with its secrets, shows the markers. A probe that
    // could not see them would pass whatever the routes did.
    let export = app
        .admin(
            Method::GET,
            "/api/v1/system/settings/export?secrets=include",
            None,
        )
        .await;
    let in_export = markers
        .iter()
        // The column pass marks the settings' sealed values again.
        .filter(|(m, w)| w.as_str() == "settings.sealed" && export.text.contains(m.as_str()))
        .count();
    assert!(
        in_export > 50,
        "the export with secrets shows {in_export} of the setting markers: {}",
        export.text.chars().take(300).collect::<String>()
    );

    let b = app.tenant_b.to_string();
    let mut wrong: Vec<String> = Vec::new();
    let mut called = 0usize;
    let mut failed: BTreeSet<String> = BTreeSet::new();
    for (who, token, role) in &readers {
        for (m, template, _) in ROUTES {
            if *m != "GET" || bound_elsewhere(template) {
                continue;
            }
            // The platform reads every route; a user reads their own.
            if who == "platform" && template.starts_with("/me") {
                continue;
            }
            let Some(path) = concrete(template, |p| seeded.ids.get(p).cloned()) else {
                continue;
            };
            let url = format!("/api/v1{path}");
            let extra: Vec<(&str, &str)> = if who == "platform" {
                vec![("x-fcp-tenant-id", b.as_str())]
            } else {
                vec![]
            };
            called += 1;
            let res = match probe(&app, token, Method::GET, &url, &extra, None).await {
                Ok(res) => res,
                Err(panic) => {
                    wrong.push(format!("{who}: GET {template}: {panic}"));
                    continue;
                }
            };
            if res.status.is_server_error() && res.status != StatusCode::SERVICE_UNAVAILABLE {
                failed.insert(format!(
                    "GET {template} {}: {}",
                    res.status,
                    res.text.chars().take(120).collect::<String>()
                ));
            }
            let body = String::from_utf8_lossy(&res.bytes);
            let shown: BTreeSet<&String> = markers
                .iter()
                .filter(|(m, _)| body.contains(m.as_str()))
                .map(|(_, w)| w)
                .filter(|w| {
                    !SHOWN_BY_DESIGN.iter().any(|(route, column, needs, _)| {
                        route == template
                            && w.starts_with(column)
                            && needs.is_none_or(|p| {
                                roles_have_permission(&[*role], p, DeploymentMode::default())
                            })
                    })
                })
                .collect();
            if !shown.is_empty() {
                wrong.push(format!(
                    "{who}: GET {template} ({}) shows {shown:?}",
                    res.status
                ));
            }
            if shows_sealed(&body) {
                wrong.push(format!(
                    "{who}: GET {template} ({}) shows a sealed value",
                    res.status
                ));
            }
        }
    }

    eprintln!(
        "secret probe: {} markers ({in_export} in the export), {called} reads by {} readers",
        markers.len(),
        readers.len()
    );
    // A route the markers broke hides what it would show.
    if !failed.is_empty() {
        wrong.push(format!(
            "reads that failed with the secrets marked: {failed:#?}"
        ));
    }
    if !not_set.is_empty() {
        wrong.push(format!(
            "secret settings the API would not take: {not_set:#?}"
        ));
    }
    if !empty.is_empty() {
        wrong.push(format!(
            "sealed columns with no row to mark (seed one): {empty:?}"
        ));
    }
    assert!(
        wrong.is_empty(),
        "{} disagreements:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    app.finish().await;
}
