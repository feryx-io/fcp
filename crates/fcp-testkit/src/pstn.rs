//! Stand-ins for the cloud PSTN providers FCP connects to
//! (`docs/CLOUD_PSTN_PROVIDERS.md`, phase P0): Twilio's REST APIs (the
//! 2010-04-01 API, Elastic SIP Trunking and Pricing, on one server) and
//! Telnyx's API v2. Neither provider can be tested live without spending
//! money, and Twilio's test credentials cannot reach trunking, so FCP's
//! tests point `[pstn.providers]` at these.
//!
//! Each speaks the routes FCP uses, in the provider's shapes, with its
//! authentication (Twilio: Basic with the account SID and Auth Token or an
//! API key; Telnyx: a bearer API key) and its errors. What is asynchronous
//! at the provider — Telnyx's number orders, both providers' emergency
//! registrations — stays pending until the test calls `settle()`. A test
//! seeds what can be bought and what the account already holds, reads what
//! the provider was left with, and can make the next requests fail or be
//! throttled.
//!
//! Error codes are the providers' where their documentation gives one
//! (Twilio 20003, 20404, 20429, 21421, 21422, 21615; Telnyx 10005, 10009,
//! 10011); elsewhere the stand-in picks one, so FCP must report a refusal
//! by its message, never match on those codes.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

/// A request the stand-in answered: its method and path (no query).
pub type Request = (String, String);

/// What a test may make the next requests do.
#[derive(Default)]
struct Faults {
    /// Answer this many requests 429, as a provider over its limit does.
    throttle: u32,
    /// Answer the next request with this status and error instead.
    refuse_next: Option<(u16, String, String)>,
}

fn form(body: &[u8]) -> HashMap<String, String> {
    url::form_urlencoded::parse(body).into_owned().collect()
}

fn query(uri: &Uri) -> Vec<(String, String)> {
    url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
        .into_owned()
        .collect()
}

fn first<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn truthy(v: Option<&String>) -> bool {
    v.is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

async fn serve(app: Router) -> anyhow::Result<String> {
    serve_on(app, None).await
}

/// On 127.0.0.1, or on every interface named by `host` (an address a
/// container can reach, as `HOST_IP`).
async fn serve_on(app: Router, host: Option<&str>) -> anyhow::Result<String> {
    let bind = if host.is_some() {
        "0.0.0.0:0"
    } else {
        "127.0.0.1:0"
    };
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let port = listener.local_addr()?.port();
    let url = format!("http://{}:{port}", host.unwrap_or("127.0.0.1"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(url)
}

// ───────────────────────────── Twilio ─────────────────────────────

/// A number Twilio offers for sale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwilioAvailable {
    pub phone_number: String,
    pub iso_country: String,
    /// `local`, `toll_free` or `mobile`.
    pub kind: String,
    pub locality: String,
    pub region: String,
    /// `none`, `any`, `local` or `foreign`.
    pub address_requirements: String,
}

impl TwilioAvailable {
    /// A US local number with no address requirement.
    pub fn us_local(phone_number: &str, locality: &str, region: &str) -> Self {
        Self {
            phone_number: phone_number.into(),
            iso_country: "US".into(),
            kind: "local".into(),
            locality: locality.into(),
            region: region.into(),
            address_requirements: "none".into(),
        }
    }
}

/// A number on the account (an IncomingPhoneNumber).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwilioNumber {
    pub sid: String,
    pub phone_number: String,
    pub friendly_name: String,
    pub trunk_sid: Option<String>,
    /// Where calls went before a trunk took the number (a TwiML app or URL).
    pub voice_url: Option<String>,
    pub address_sid: Option<String>,
    pub bundle_sid: Option<String>,
    pub emergency_address_sid: Option<String>,
    /// `unregistered`, `pending-registration`, `registered`,
    /// `registration-failure`, `pending-unregistration`.
    pub emergency_address_status: String,
}

/// An address on the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwilioAddress {
    pub sid: String,
    pub customer_name: String,
    pub street: String,
    pub city: String,
    pub region: String,
    pub postal_code: String,
    pub iso_country: String,
    pub emergency_enabled: bool,
}

/// An origination URL on a trunk: where Twilio sends calls for its numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwilioOrigination {
    pub sid: String,
    pub sip_url: String,
    pub priority: u32,
    pub weight: u32,
    pub enabled: bool,
}

/// An Elastic SIP trunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwilioTrunk {
    pub sid: String,
    pub friendly_name: String,
    pub domain_name: String,
    pub secure: bool,
    pub origination: Vec<TwilioOrigination>,
    /// Credential lists associated for termination, by sid.
    pub credential_lists: Vec<String>,
    /// IP access control lists associated for termination, by sid.
    pub ip_access_control_lists: Vec<String>,
}

/// A credential list and its credentials (username, password).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwilioCredentialList {
    pub sid: String,
    pub friendly_name: String,
    pub credentials: Vec<(String, String, String)>,
}

#[derive(Default)]
struct TwilioData {
    available: Vec<TwilioAvailable>,
    numbers: BTreeMap<String, TwilioNumber>,
    addresses: BTreeMap<String, TwilioAddress>,
    trunks: BTreeMap<String, TwilioTrunk>,
    credential_lists: BTreeMap<String, TwilioCredentialList>,
    /// Monthly price by country and number type.
    prices: HashMap<(String, String), String>,
    /// Numbers whose emergency registration fails (the MSAG refuses them).
    emergency_refused: Vec<String>,
    requests: Vec<Request>,
    faults: Faults,
}

struct TwilioState {
    account_sid: String,
    /// The Basic credentials accepted: (user, password).
    secrets: Mutex<Vec<(String, String)>>,
    /// API keys refused the trunking API, as a Restricted key is.
    restricted: Mutex<Vec<String>>,
    data: Mutex<TwilioData>,
}

/// A stand-in Twilio: `url()` serves the 2010-04-01 API (`/2010-04-01/…`),
/// Elastic SIP Trunking (`/v1/Trunks…`) and Pricing (`/v1/PhoneNumbers/…`),
/// so one URL stands for `api.twilio.com`, `trunking.twilio.com` and
/// `pricing.twilio.com`.
pub struct StandInTwilio {
    url: String,
    state: Arc<TwilioState>,
}

fn sid(prefix: &str) -> String {
    format!("{prefix}{}", uuid::Uuid::new_v4().simple())
}

/// Twilio's error body.
fn twilio_error(status: u16, code: u32, message: &str) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST);
    (
        status,
        Json(json!({
            "code": code,
            "message": message,
            "more_info": format!("https://www.twilio.com/docs/errors/{code}"),
            "status": status.as_u16(),
        })),
    )
        .into_response()
}

fn twilio_not_found(path: &str) -> Response {
    twilio_error(
        404,
        20404,
        &format!("The requested resource {path} was not found"),
    )
}

fn basic_of(headers: &HeaderMap) -> Option<(String, String)> {
    let value = headers.get("authorization")?.to_str().ok()?;
    let encoded = value.strip_prefix("Basic ")?;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (user, pass) = text.split_once(':')?;
    Some((user.to_string(), pass.to_string()))
}

impl TwilioNumber {
    fn json(&self, account: &str) -> Value {
        json!({
            "sid": self.sid,
            "account_sid": account,
            "phone_number": self.phone_number,
            "friendly_name": self.friendly_name,
            "trunk_sid": self.trunk_sid,
            "voice_url": self.voice_url,
            "voice_application_sid": null,
            "address_sid": self.address_sid,
            "bundle_sid": self.bundle_sid,
            "emergency_address_sid": self.emergency_address_sid,
            "emergency_address_status": self.emergency_address_status,
            "emergency_status": if self.emergency_address_status == "registered" { "Active" } else { "Inactive" },
            "capabilities": {"voice": true, "sms": true, "mms": false, "fax": false},
            "status": "in-use",
        })
    }
}

impl TwilioAddress {
    fn json(&self, account: &str) -> Value {
        json!({
            "sid": self.sid,
            "account_sid": account,
            "customer_name": self.customer_name,
            "street": self.street,
            "city": self.city,
            "region": self.region,
            "postal_code": self.postal_code,
            "iso_country": self.iso_country,
            "emergency_enabled": self.emergency_enabled,
            "validated": true,
            "verified": true,
        })
    }
}

impl TwilioTrunk {
    fn json(&self, account: &str) -> Value {
        json!({
            "sid": self.sid,
            "account_sid": account,
            "friendly_name": self.friendly_name,
            "domain_name": self.domain_name,
            "secure": self.secure,
            "cnam_lookup_enabled": false,
            "transfer_mode": "disable-all",
        })
    }
}

impl TwilioOrigination {
    fn json(&self, trunk: &str) -> Value {
        json!({
            "sid": self.sid,
            "trunk_sid": trunk,
            "sip_url": self.sip_url,
            "priority": self.priority,
            "weight": self.weight,
            "enabled": self.enabled,
        })
    }
}

/// One page of a 2010-04-01 list, by `PageSize` and `Page`.
fn twilio_page(key: &str, items: Vec<Value>, q: &[(String, String)], path: &str) -> Value {
    let size: usize = first(q, "PageSize")
        .and_then(|s| s.parse().ok())
        .unwrap_or(50)
        .clamp(1, 1000);
    let page: usize = first(q, "Page").and_then(|s| s.parse().ok()).unwrap_or(0);
    let total = items.len();
    let shown: Vec<Value> = items.into_iter().skip(page * size).take(size).collect();
    let next =
        ((page + 1) * size < total).then(|| format!("{path}?PageSize={size}&Page={}", page + 1));
    json!({key: shown, "page": page, "page_size": size, "next_page_uri": next})
}

impl StandInTwilio {
    /// A Twilio account `account_sid` that accepts its Auth Token.
    pub async fn start(account_sid: &str, auth_token: &str) -> anyhow::Result<Self> {
        let state = Arc::new(TwilioState {
            account_sid: account_sid.to_string(),
            secrets: Mutex::new(vec![(account_sid.to_string(), auth_token.to_string())]),
            restricted: Mutex::new(Vec::new()),
            data: Mutex::new(TwilioData::default()),
        });
        let app = Router::new()
            .fallback(twilio_route)
            .with_state(Arc::clone(&state));
        let url = serve(app).await?;
        Ok(Self { url, state })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn account_sid(&self) -> &str {
        &self.state.account_sid
    }

    /// Accept an API key as a Restricted key: Twilio's Restricted keys have
    /// no permissions for the Elastic SIP Trunking API, so it is refused there.
    pub fn accept_restricted_key(&self, key_sid: &str, secret: &str) {
        self.accept_api_key(key_sid, secret);
        self.state
            .restricted
            .lock()
            .unwrap()
            .push(key_sid.to_string());
    }

    /// Accept an API key (`SK…`) and its secret as well.
    pub fn accept_api_key(&self, key_sid: &str, secret: &str) {
        self.state
            .secrets
            .lock()
            .unwrap()
            .push((key_sid.to_string(), secret.to_string()));
    }

    /// Offer numbers for sale.
    pub fn offer(&self, numbers: impl IntoIterator<Item = TwilioAvailable>) {
        self.state.data.lock().unwrap().available.extend(numbers);
    }

    /// The monthly price of a number type in a country, as Pricing says.
    pub fn price(&self, iso_country: &str, kind: &str, monthly: &str) {
        self.state
            .data
            .lock()
            .unwrap()
            .prices
            .insert((iso_country.into(), kind.into()), monthly.into());
    }

    /// A number already on the account, ringing `voice_url` (or nothing).
    pub fn own(&self, phone_number: &str, voice_url: Option<&str>) -> String {
        let n = TwilioNumber {
            sid: sid("PN"),
            phone_number: phone_number.into(),
            friendly_name: phone_number.into(),
            trunk_sid: None,
            voice_url: voice_url.map(String::from),
            address_sid: None,
            bundle_sid: None,
            emergency_address_sid: None,
            emergency_address_status: "unregistered".into(),
        };
        let id = n.sid.clone();
        self.state
            .data
            .lock()
            .unwrap()
            .numbers
            .insert(id.clone(), n);
        id
    }

    /// Make the emergency registration of `phone_number` fail (an address
    /// the MSAG does not have).
    pub fn refuse_emergency(&self, phone_number: &str) {
        self.state
            .data
            .lock()
            .unwrap()
            .emergency_refused
            .push(phone_number.into());
    }

    /// Finish what Twilio does later: emergency registrations and
    /// unregistrations.
    pub fn settle(&self) {
        let mut d = self.state.data.lock().unwrap();
        let refused = d.emergency_refused.clone();
        for n in d.numbers.values_mut() {
            match n.emergency_address_status.as_str() {
                "pending-registration" => {
                    n.emergency_address_status = if refused.contains(&n.phone_number) {
                        "registration-failure".into()
                    } else {
                        "registered".into()
                    };
                }
                "pending-unregistration" => {
                    n.emergency_address_sid = None;
                    n.emergency_address_status = "unregistered".into();
                }
                _ => {}
            }
        }
    }

    /// Answer the next `n` requests 429 (error 20429).
    pub fn throttle(&self, n: u32) {
        self.state.data.lock().unwrap().faults.throttle = n;
    }

    /// Answer the next request with `status`, Twilio error `code` and
    /// `message`.
    pub fn refuse_next(&self, status: u16, code: u32, message: &str) {
        self.state.data.lock().unwrap().faults.refuse_next =
            Some((status, code.to_string(), message.into()));
    }

    pub fn numbers(&self) -> Vec<TwilioNumber> {
        self.state
            .data
            .lock()
            .unwrap()
            .numbers
            .values()
            .cloned()
            .collect()
    }

    pub fn number(&self, phone_number: &str) -> Option<TwilioNumber> {
        self.numbers()
            .into_iter()
            .find(|n| n.phone_number == phone_number)
    }

    pub fn trunks(&self) -> Vec<TwilioTrunk> {
        self.state
            .data
            .lock()
            .unwrap()
            .trunks
            .values()
            .cloned()
            .collect()
    }

    pub fn credential_lists(&self) -> Vec<TwilioCredentialList> {
        self.state
            .data
            .lock()
            .unwrap()
            .credential_lists
            .values()
            .cloned()
            .collect()
    }

    pub fn addresses(&self) -> Vec<TwilioAddress> {
        self.state
            .data
            .lock()
            .unwrap()
            .addresses
            .values()
            .cloned()
            .collect()
    }

    /// Every request answered, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.state.data.lock().unwrap().requests.clone()
    }
}

async fn twilio_route(
    State(s): State<Arc<TwilioState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().to_string();
    let mut d = s.data.lock().unwrap();
    d.requests.push((method.to_string(), path.clone()));
    if d.faults.throttle > 0 {
        d.faults.throttle -= 1;
        return twilio_error(429, 20429, "Too Many Requests");
    }
    if let Some((status, code, message)) = d.faults.refuse_next.take() {
        return twilio_error(status, code.parse().unwrap_or(20001), &message);
    }
    let user = match basic_of(&headers) {
        Some(pair) if s.secrets.lock().unwrap().contains(&pair) => pair.0,
        _ => return twilio_error(401, 20003, "Authenticate"),
    };
    let acct = s.account_sid.clone();
    // Twilio's API keys: none but a Main key reads the account itself, and
    // a Restricted key has no trunking permissions (20003 Permission Denied).
    if user.starts_with("SK") {
        if path.trim_end_matches(".json") == format!("/2010-04-01/Accounts/{acct}") {
            return twilio_error(401, 20003, "Permission Denied");
        }
        if path.starts_with("/v1/Trunks") && s.restricted.lock().unwrap().contains(&user) {
            return twilio_error(401, 20003, "Permission Denied");
        }
    }
    let q = query(&uri);
    let f = form(&body);
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    let m = method.as_str();

    // ── The 2010-04-01 API, under the account. ──
    if let ["2010-04-01", "Accounts", rest @ ..] = segs.as_slice() {
        let Some((account_seg, rest)) = rest.split_first() else {
            return twilio_not_found(&path);
        };
        let account = account_seg.trim_end_matches(".json");
        if account != acct {
            return twilio_error(403, 20003, "This account cannot reach that account");
        }
        return match (m, rest) {
            ("GET", []) => Json(json!({
                "sid": acct, "friendly_name": "Stand-in", "status": "active", "type": "Full",
            }))
            .into_response(),
            ("GET", ["AvailablePhoneNumbers", iso, kind]) => {
                let kind = match kind.trim_end_matches(".json") {
                    "Local" => "local",
                    "TollFree" => "toll_free",
                    "Mobile" => "mobile",
                    _ => return twilio_not_found(&path),
                };
                if first(&q, "AreaCode") == Some("533") {
                    return Json(json!({"available_phone_numbers": []})).into_response();
                }
                let found: Vec<Value> = d
                    .available
                    .iter()
                    .filter(|a| a.iso_country == *iso && a.kind == kind)
                    .filter(|a| {
                        first(&q, "AreaCode")
                            .is_none_or(|c| a.phone_number.starts_with(&format!("+1{c}")))
                    })
                    .filter(|a| first(&q, "Contains").is_none_or(|c| a.phone_number.contains(c)))
                    .filter(|a| {
                        first(&q, "InLocality").is_none_or(|l| a.locality.eq_ignore_ascii_case(l))
                    })
                    .filter(|a| {
                        first(&q, "ExcludeAllAddressRequired") != Some("true")
                            || a.address_requirements != "any"
                    })
                    .take(
                        first(&q, "PageSize")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(50),
                    )
                    .map(|a| {
                        json!({
                            "friendly_name": a.phone_number,
                            "phone_number": a.phone_number,
                            "locality": a.locality,
                            "region": a.region,
                            "iso_country": a.iso_country,
                            "address_requirements": a.address_requirements,
                            "beta": false,
                            "capabilities": {"voice": true, "SMS": true, "MMS": false},
                        })
                    })
                    .collect();
                Json(json!({"available_phone_numbers": found})).into_response()
            }
            ("GET", ["IncomingPhoneNumbers.json"]) => {
                let items: Vec<Value> = d
                    .numbers
                    .values()
                    .filter(|n| first(&q, "PhoneNumber").is_none_or(|p| n.phone_number == p))
                    .map(|n| n.json(&acct))
                    .collect();
                Json(twilio_page("incoming_phone_numbers", items, &q, &path)).into_response()
            }
            ("POST", ["IncomingPhoneNumbers.json"]) => {
                let Some(wanted) = f.get("PhoneNumber") else {
                    return twilio_error(400, 21421, "PhoneNumber is required");
                };
                if wanted == "+15005550001" {
                    return twilio_error(400, 21421, "PhoneNumber is invalid");
                }
                let Some(i) = d.available.iter().position(|a| &a.phone_number == wanted) else {
                    return twilio_error(400, 21422, "PhoneNumber is not available");
                };
                let offered = d.available[i].clone();
                let needs_address = offered.address_requirements != "none";
                let address = f.get("AddressSid").cloned();
                if needs_address
                    && !address
                        .as_ref()
                        .is_some_and(|a| d.addresses.contains_key(a))
                {
                    return twilio_error(
                        400,
                        21615,
                        "Phone Number Requires an Address but the 'AddressSid' parameter was empty.",
                    );
                }
                if let Some(t) = f.get("TrunkSid") {
                    if !d.trunks.contains_key(t) {
                        return twilio_error(400, 21234, "TrunkSid is not valid");
                    }
                }
                d.available.remove(i);
                let n = TwilioNumber {
                    sid: sid("PN"),
                    phone_number: wanted.clone(),
                    friendly_name: f
                        .get("FriendlyName")
                        .cloned()
                        .unwrap_or_else(|| wanted.clone()),
                    trunk_sid: f.get("TrunkSid").cloned(),
                    voice_url: None,
                    address_sid: address,
                    bundle_sid: f.get("BundleSid").cloned(),
                    emergency_address_sid: None,
                    emergency_address_status: "unregistered".into(),
                };
                let body = n.json(&acct);
                d.numbers.insert(n.sid.clone(), n);
                (StatusCode::CREATED, Json(body)).into_response()
            }
            (_, ["IncomingPhoneNumbers", pn]) => {
                let pn = pn.trim_end_matches(".json").to_string();
                if !d.numbers.contains_key(&pn) {
                    return twilio_not_found(&path);
                }
                match m {
                    "GET" => Json(d.numbers[&pn].json(&acct)).into_response(),
                    "DELETE" => {
                        d.numbers.remove(&pn);
                        StatusCode::NO_CONTENT.into_response()
                    }
                    "POST" => {
                        if let Some(t) = f.get("TrunkSid") {
                            if !t.is_empty() && !d.trunks.contains_key(t) {
                                return twilio_error(400, 21234, "TrunkSid is not valid");
                            }
                        }
                        if let Some(a) = f.get("EmergencyAddressSid") {
                            if !a.is_empty() {
                                match d.addresses.get(a) {
                                    Some(addr) if addr.emergency_enabled => {}
                                    _ => {
                                        return twilio_error(
                                            400,
                                            21651,
                                            "The address is not enabled for emergency calling",
                                        )
                                    }
                                }
                            }
                        }
                        let n = d.numbers.get_mut(&pn).unwrap();
                        if let Some(name) = f.get("FriendlyName") {
                            n.friendly_name = name.clone();
                        }
                        if let Some(t) = f.get("TrunkSid") {
                            // Setting a trunk takes the number from where it rang.
                            n.trunk_sid = (!t.is_empty()).then(|| t.clone());
                            if n.trunk_sid.is_some() {
                                n.voice_url = None;
                            }
                        }
                        if let Some(a) = f.get("EmergencyAddressSid") {
                            if a.is_empty() {
                                if n.emergency_address_sid.is_some() {
                                    n.emergency_address_status = "pending-unregistration".into();
                                }
                            } else {
                                // An address is changed by clearing it first.
                                if n.emergency_address_sid.is_some() {
                                    return twilio_error(
                                        400,
                                        21650,
                                        "Clear the emergency address before setting another",
                                    );
                                }
                                n.emergency_address_sid = Some(a.clone());
                                n.emergency_address_status = "pending-registration".into();
                            }
                        }
                        Json(n.json(&acct)).into_response()
                    }
                    _ => twilio_not_found(&path),
                }
            }
            ("GET", ["Addresses.json"]) => {
                let items: Vec<Value> = d.addresses.values().map(|a| a.json(&acct)).collect();
                Json(twilio_page("addresses", items, &q, &path)).into_response()
            }
            ("POST", ["Addresses.json"]) => {
                for key in [
                    "CustomerName",
                    "Street",
                    "City",
                    "Region",
                    "PostalCode",
                    "IsoCountry",
                ] {
                    if f.get(key).is_none_or(|v| v.is_empty()) {
                        return twilio_error(400, 21604, &format!("{key} is required"));
                    }
                }
                let a = TwilioAddress {
                    sid: sid("AD"),
                    customer_name: f["CustomerName"].clone(),
                    street: f["Street"].clone(),
                    city: f["City"].clone(),
                    region: f["Region"].clone(),
                    postal_code: f["PostalCode"].clone(),
                    iso_country: f["IsoCountry"].clone(),
                    emergency_enabled: truthy(f.get("EmergencyEnabled")),
                };
                let body = a.json(&acct);
                d.addresses.insert(a.sid.clone(), a);
                (StatusCode::CREATED, Json(body)).into_response()
            }
            ("DELETE", ["Addresses", ad]) => {
                let ad = ad.trim_end_matches(".json");
                if d.numbers
                    .values()
                    .any(|n| n.emergency_address_sid.as_deref() == Some(ad))
                {
                    return twilio_error(400, 21625, "The address is in use for emergency calling");
                }
                match d.addresses.remove(ad) {
                    Some(_) => StatusCode::NO_CONTENT.into_response(),
                    None => twilio_not_found(&path),
                }
            }
            ("GET", ["SIP", "CredentialLists.json"]) => {
                let items: Vec<Value> = d
                    .credential_lists
                    .values()
                    .map(|c| json!({"sid": c.sid, "friendly_name": c.friendly_name}))
                    .collect();
                Json(twilio_page("credential_lists", items, &q, &path)).into_response()
            }
            ("POST", ["SIP", "CredentialLists.json"]) => {
                let c = TwilioCredentialList {
                    sid: sid("CL"),
                    friendly_name: f.get("FriendlyName").cloned().unwrap_or_default(),
                    credentials: Vec::new(),
                };
                let body = json!({"sid": c.sid, "friendly_name": c.friendly_name});
                d.credential_lists.insert(c.sid.clone(), c);
                (StatusCode::CREATED, Json(body)).into_response()
            }
            ("DELETE", ["SIP", "CredentialLists", cl]) => {
                let cl = cl.trim_end_matches(".json");
                match d.credential_lists.remove(cl) {
                    Some(_) => {
                        for t in d.trunks.values_mut() {
                            t.credential_lists.retain(|c| c != cl);
                        }
                        StatusCode::NO_CONTENT.into_response()
                    }
                    None => twilio_not_found(&path),
                }
            }
            ("GET", ["SIP", "CredentialLists", cl, "Credentials.json"]) => {
                let Some(c) = d.credential_lists.get(*cl) else {
                    return twilio_not_found(&path);
                };
                // Twilio never returns a credential's password.
                let items: Vec<Value> = c
                    .credentials
                    .iter()
                    .map(|(sid, user, _)| json!({"sid": sid, "username": user}))
                    .collect();
                Json(twilio_page("credentials", items, &q, &path)).into_response()
            }
            ("POST", ["SIP", "CredentialLists", cl, "Credentials.json"]) => {
                let (Some(user), Some(pass)) = (f.get("Username"), f.get("Password")) else {
                    return twilio_error(400, 21604, "Username and Password are required");
                };
                // Twilio's rule: 12 characters, a digit, upper and lower case.
                let strong = pass.len() >= 12
                    && pass.chars().any(|c| c.is_ascii_digit())
                    && pass.chars().any(|c| c.is_ascii_uppercase())
                    && pass.chars().any(|c| c.is_ascii_lowercase());
                if !strong {
                    return twilio_error(400, 21625, "Password is not strong enough");
                }
                let Some(c) = d.credential_lists.get_mut(*cl) else {
                    return twilio_not_found(&path);
                };
                let cr = sid("CR");
                c.credentials.push((cr.clone(), user.clone(), pass.clone()));
                (
                    StatusCode::CREATED,
                    Json(json!({"sid": cr, "username": user})),
                )
                    .into_response()
            }
            _ => twilio_not_found(&path),
        };
    }

    // ── Pricing. ──
    if let ["v1", "PhoneNumbers", "Countries", iso] = segs.as_slice() {
        if m != "GET" {
            return twilio_not_found(&path);
        }
        let prices: Vec<Value> = d
            .prices
            .iter()
            .filter(|((c, _), _)| c == iso)
            .map(|((_, kind), price)| {
                json!({"number_type": kind, "base_price": price, "current_price": price})
            })
            .collect();
        return Json(json!({
            "iso_country": iso, "country": iso, "price_unit": "USD", "phone_number_prices": prices,
        }))
        .into_response();
    }

    // ── Elastic SIP Trunking. ──
    if let ["v1", "Trunks", rest @ ..] = segs.as_slice() {
        return match (m, rest) {
            ("GET", []) => {
                let items: Vec<Value> = d.trunks.values().map(|t| t.json(&acct)).collect();
                Json(json!({"trunks": items, "meta": {"next_page_url": null}})).into_response()
            }
            ("POST", []) => {
                let domain = f.get("DomainName").cloned().unwrap_or_default();
                if !domain.is_empty() && !domain.ends_with(".pstn.twilio.com") {
                    return twilio_error(400, 21245, "DomainName must end in pstn.twilio.com");
                }
                if !domain.is_empty() && d.trunks.values().any(|t| t.domain_name == domain) {
                    return twilio_error(409, 21248, "DomainName is already in use");
                }
                let t = TwilioTrunk {
                    sid: sid("TK"),
                    friendly_name: f.get("FriendlyName").cloned().unwrap_or_default(),
                    domain_name: domain,
                    secure: truthy(f.get("Secure")),
                    origination: Vec::new(),
                    credential_lists: Vec::new(),
                    ip_access_control_lists: Vec::new(),
                };
                let body = t.json(&acct);
                d.trunks.insert(t.sid.clone(), t);
                (StatusCode::CREATED, Json(body)).into_response()
            }
            (_, [tk, sub @ ..]) => {
                let tk = tk.to_string();
                if !d.trunks.contains_key(&tk) {
                    return twilio_not_found(&path);
                }
                match (m, sub) {
                    ("GET", []) => Json(d.trunks[&tk].json(&acct)).into_response(),
                    ("POST", []) => {
                        let t = d.trunks.get_mut(&tk).unwrap();
                        if let Some(name) = f.get("FriendlyName") {
                            t.friendly_name = name.clone();
                        }
                        if f.contains_key("Secure") {
                            t.secure = truthy(f.get("Secure"));
                        }
                        Json(t.json(&acct)).into_response()
                    }
                    ("DELETE", []) => {
                        d.trunks.remove(&tk);
                        for n in d.numbers.values_mut() {
                            if n.trunk_sid.as_deref() == Some(&tk) {
                                n.trunk_sid = None;
                            }
                        }
                        StatusCode::NO_CONTENT.into_response()
                    }
                    ("GET", ["OriginationUrls"]) => {
                        let items: Vec<Value> = d.trunks[&tk]
                            .origination
                            .iter()
                            .map(|o| o.json(&tk))
                            .collect();
                        Json(json!({"origination_urls": items, "meta": {"next_page_url": null}}))
                            .into_response()
                    }
                    ("POST", ["OriginationUrls"]) => {
                        let Some(url) = f.get("SipUrl") else {
                            return twilio_error(400, 21604, "SipUrl is required");
                        };
                        if url.starts_with("sips:") {
                            return twilio_error(
                                400,
                                21246,
                                "SipUrl must be sip:; use ;transport=tls for TLS",
                            );
                        }
                        let t = d.trunks.get_mut(&tk).unwrap();
                        if t.origination.len() >= 10 {
                            return twilio_error(
                                400,
                                21247,
                                "A trunk has at most 10 origination URLs",
                            );
                        }
                        let o = TwilioOrigination {
                            sid: sid("OU"),
                            sip_url: url.clone(),
                            priority: f.get("Priority").and_then(|p| p.parse().ok()).unwrap_or(10),
                            weight: f.get("Weight").and_then(|p| p.parse().ok()).unwrap_or(10),
                            enabled: f
                                .get("Enabled")
                                .is_none_or(|e| e.eq_ignore_ascii_case("true")),
                        };
                        let body = o.json(&tk);
                        t.origination.push(o);
                        (StatusCode::CREATED, Json(body)).into_response()
                    }
                    ("DELETE", ["OriginationUrls", ou]) => {
                        let t = d.trunks.get_mut(&tk).unwrap();
                        let before = t.origination.len();
                        t.origination.retain(|o| o.sid != *ou);
                        if t.origination.len() == before {
                            return twilio_not_found(&path);
                        }
                        StatusCode::NO_CONTENT.into_response()
                    }
                    ("GET", ["CredentialLists"]) => {
                        let items: Vec<Value> = d.trunks[&tk]
                            .credential_lists
                            .iter()
                            .map(|c| json!({"sid": c, "trunk_sid": tk}))
                            .collect();
                        Json(json!({"credential_lists": items, "meta": {"next_page_url": null}}))
                            .into_response()
                    }
                    ("POST", ["CredentialLists"]) => {
                        let Some(cl) = f.get("CredentialListSid").cloned() else {
                            return twilio_error(400, 21604, "CredentialListSid is required");
                        };
                        if !d.credential_lists.contains_key(&cl) {
                            return twilio_not_found(&path);
                        }
                        let t = d.trunks.get_mut(&tk).unwrap();
                        if !t.credential_lists.contains(&cl) {
                            t.credential_lists.push(cl.clone());
                        }
                        (
                            StatusCode::CREATED,
                            Json(json!({"sid": cl, "trunk_sid": tk})),
                        )
                            .into_response()
                    }
                    ("DELETE", ["CredentialLists", cl]) => {
                        let t = d.trunks.get_mut(&tk).unwrap();
                        t.credential_lists.retain(|c| c != cl);
                        StatusCode::NO_CONTENT.into_response()
                    }
                    ("GET", ["PhoneNumbers"]) => {
                        let items: Vec<Value> = d
                            .numbers
                            .values()
                            .filter(|n| n.trunk_sid.as_deref() == Some(&tk))
                            .map(|n| n.json(&acct))
                            .collect();
                        Json(json!({"phone_numbers": items, "meta": {"next_page_url": null}}))
                            .into_response()
                    }
                    ("POST", ["PhoneNumbers"]) => {
                        let Some(pn) = f.get("PhoneNumberSid").cloned() else {
                            return twilio_error(400, 21604, "PhoneNumberSid is required");
                        };
                        let Some(n) = d.numbers.get_mut(&pn) else {
                            return twilio_not_found(&path);
                        };
                        n.trunk_sid = Some(tk.clone());
                        n.voice_url = None;
                        let body = n.json(&acct);
                        (StatusCode::CREATED, Json(body)).into_response()
                    }
                    ("DELETE", ["PhoneNumbers", pn]) => match d.numbers.get_mut(*pn) {
                        Some(n) if n.trunk_sid.as_deref() == Some(&tk) => {
                            n.trunk_sid = None;
                            StatusCode::NO_CONTENT.into_response()
                        }
                        _ => twilio_not_found(&path),
                    },
                    _ => twilio_not_found(&path),
                }
            }
            _ => twilio_not_found(&path),
        };
    }
    twilio_not_found(&path)
}

// ───────────────────────────── Telnyx ─────────────────────────────

/// A number Telnyx offers for sale, with its price.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelnyxAvailable {
    pub phone_number: String,
    pub country_code: String,
    /// `local`, `toll_free`, `mobile`, `national`.
    pub phone_number_type: String,
    pub locality: String,
    pub administrative_area: String,
    pub monthly_cost: String,
    pub upfront_cost: String,
}

impl TelnyxAvailable {
    /// A US local number at a dollar a month.
    pub fn us_local(phone_number: &str, locality: &str, area: &str) -> Self {
        Self {
            phone_number: phone_number.into(),
            country_code: "US".into(),
            phone_number_type: "local".into(),
            locality: locality.into(),
            administrative_area: area.into(),
            monthly_cost: "1.00".into(),
            upfront_cost: "1.00".into(),
        }
    }
}

/// A number on the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelnyxNumber {
    pub id: String,
    pub phone_number: String,
    pub connection_id: Option<String>,
    pub customer_reference: Option<String>,
    pub tags: Vec<String>,
    pub emergency_enabled: bool,
    pub emergency_address_id: Option<String>,
    /// `disabled`, `provisioning`, `active`, `deprovisioning`,
    /// `provisioning-failed`.
    pub emergency_status: String,
    pub cnam_listing_enabled: bool,
    pub cnam_listing_details: Option<String>,
}

/// A number order: `pending` until `settle()`, then `success` or
/// `failure` (any number refused fails it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelnyxOrder {
    pub id: String,
    pub status: String,
    pub phone_numbers: Vec<String>,
    pub connection_id: Option<String>,
    pub customer_reference: Option<String>,
}

#[derive(Default)]
struct TelnyxData {
    available: Vec<TelnyxAvailable>,
    numbers: BTreeMap<String, TelnyxNumber>,
    orders: BTreeMap<String, TelnyxOrder>,
    /// Numbers an order will fail to deliver.
    order_refused: Vec<String>,
    /// Credential connections, FQDN connections and outbound voice profiles
    /// as stored: the body asked for, with Telnyx's own fields added.
    connections: BTreeMap<String, Value>,
    profiles: BTreeMap<String, Value>,
    /// An FQDN connection's inbound targets (`/v2/fqdns`).
    fqdns: BTreeMap<String, Value>,
    addresses: BTreeMap<String, Value>,
    emergency_refused: Vec<String>,
    requests: Vec<Request>,
    faults: Faults,
}

struct TelnyxState {
    api_key: String,
    data: Mutex<TelnyxData>,
}

/// A stand-in Telnyx API v2: `url()` stands for `https://api.telnyx.com`
/// (requests go to `/v2/…`).
pub struct StandInTelnyx {
    url: String,
    state: Arc<TelnyxState>,
}

fn telnyx_error(status: u16, code: &str, title: &str, detail: &str) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY),
        Json(json!({"errors": [{"code": code, "title": title, "detail": detail}]})),
    )
        .into_response()
}

fn telnyx_not_found() -> Response {
    telnyx_error(
        404,
        "10005",
        "Resource not found",
        "The requested resource was not found.",
    )
}

fn telnyx_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl TelnyxNumber {
    fn json(&self) -> Value {
        json!({
            "id": self.id,
            "record_type": "phone_number",
            "phone_number": self.phone_number,
            "status": "active",
            "connection_id": self.connection_id,
            "customer_reference": self.customer_reference,
            "tags": self.tags,
            "emergency_enabled": self.emergency_enabled,
            "emergency_address_id": self.emergency_address_id,
            "emergency_status": self.emergency_status,
            "phone_number_type": "local",
        })
    }

    fn voice_json(&self) -> Value {
        json!({
            "id": self.id,
            "record_type": "voice_settings",
            "connection_id": self.connection_id,
            "cnam_listing": {
                "cnam_listing_enabled": self.cnam_listing_enabled,
                "cnam_listing_details": self.cnam_listing_details,
            },
        })
    }
}

impl TelnyxOrder {
    fn json(&self, numbers: &BTreeMap<String, TelnyxNumber>) -> Value {
        let phone_numbers: Vec<Value> = self
            .phone_numbers
            .iter()
            .map(|p| {
                let id = numbers
                    .values()
                    .find(|n| &n.phone_number == p)
                    .map(|n| n.id.clone());
                json!({
                    "phone_number": p,
                    "id": id,
                    "status": match self.status.as_str() { "success" => "success", "failure" => "failure", _ => "pending" },
                    "requirements_status": "requirement-info-exception-free",
                })
            })
            .collect();
        json!({
            "id": self.id,
            "record_type": "number_order",
            "status": self.status,
            "phone_numbers": phone_numbers,
            "phone_numbers_count": self.phone_numbers.len(),
            "connection_id": self.connection_id,
            "customer_reference": self.customer_reference,
            "requirements_met": true,
        })
    }
}

/// `{"data": [...], "meta": …}`, by `page[number]` and `page[size]`.
fn telnyx_page(items: Vec<Value>, q: &[(String, String)]) -> Value {
    let size: usize = first(q, "page[size]")
        .and_then(|s| s.parse().ok())
        .unwrap_or(20)
        .clamp(1, 250);
    let page: usize = first(q, "page[number]")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);
    let total = items.len();
    let shown: Vec<Value> = items
        .into_iter()
        .skip((page - 1) * size)
        .take(size)
        .collect();
    json!({
        "data": shown,
        "meta": {
            "page_number": page,
            "page_size": size,
            "total_results": total,
            "total_pages": total.div_ceil(size).max(1),
        },
    })
}

/// Merge `patch` into `into`, object keys deep (as Telnyx's PATCH does).
fn merge(into: &mut Value, patch: &Value) {
    match (into, patch) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (a, b) => *a = b.clone(),
    }
}

impl StandInTelnyx {
    /// A Telnyx account that accepts the API key `api_key`.
    pub async fn start(api_key: &str) -> anyhow::Result<Self> {
        Self::start_on(None, api_key).await
    }

    /// As [`Self::start`], on every interface and addressed by `host`
    /// when given: for a service in a container.
    pub async fn start_on(host: Option<&str>, api_key: &str) -> anyhow::Result<Self> {
        let state = Arc::new(TelnyxState {
            api_key: api_key.to_string(),
            data: Mutex::new(TelnyxData::default()),
        });
        let app = Router::new()
            .fallback(telnyx_route)
            .with_state(Arc::clone(&state));
        let url = serve_on(app, host).await?;
        Ok(Self { url, state })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Offer numbers for sale.
    pub fn offer(&self, numbers: impl IntoIterator<Item = TelnyxAvailable>) {
        self.state.data.lock().unwrap().available.extend(numbers);
    }

    /// A number already on the account, on `connection_id` (or none).
    pub fn own(&self, phone_number: &str, connection_id: Option<&str>) -> String {
        let n = TelnyxNumber {
            id: telnyx_id(),
            phone_number: phone_number.into(),
            connection_id: connection_id.map(String::from),
            customer_reference: None,
            tags: Vec::new(),
            emergency_enabled: false,
            emergency_address_id: None,
            emergency_status: "disabled".into(),
            cnam_listing_enabled: false,
            cnam_listing_details: None,
        };
        let id = n.id.clone();
        self.state
            .data
            .lock()
            .unwrap()
            .numbers
            .insert(id.clone(), n);
        id
    }

    /// Make an order that includes `phone_number` fail at `settle()`.
    pub fn refuse_order(&self, phone_number: &str) {
        self.state
            .data
            .lock()
            .unwrap()
            .order_refused
            .push(phone_number.into());
    }

    /// Make enabling emergency calling on `phone_number` fail.
    pub fn refuse_emergency(&self, phone_number: &str) {
        self.state
            .data
            .lock()
            .unwrap()
            .emergency_refused
            .push(phone_number.into());
    }

    /// Finish what Telnyx does later: pending orders (their numbers
    /// joining the account on the order's connection) and emergency
    /// provisioning.
    pub fn settle(&self) {
        let mut d = self.state.data.lock().unwrap();
        let pending: Vec<String> = d
            .orders
            .values()
            .filter(|o| o.status == "pending")
            .map(|o| o.id.clone())
            .collect();
        for id in pending {
            let order = d.orders[&id].clone();
            let failed = order
                .phone_numbers
                .iter()
                .any(|p| d.order_refused.contains(p));
            if failed {
                d.orders.get_mut(&id).unwrap().status = "failure".into();
                // What failed is offered again.
                continue;
            }
            for p in &order.phone_numbers {
                d.available.retain(|a| &a.phone_number != p);
                let n = TelnyxNumber {
                    id: telnyx_id(),
                    phone_number: p.clone(),
                    connection_id: order.connection_id.clone(),
                    customer_reference: order.customer_reference.clone(),
                    tags: Vec::new(),
                    emergency_enabled: false,
                    emergency_address_id: None,
                    emergency_status: "disabled".into(),
                    cnam_listing_enabled: false,
                    cnam_listing_details: None,
                };
                d.numbers.insert(n.id.clone(), n);
            }
            d.orders.get_mut(&id).unwrap().status = "success".into();
        }
        let refused = d.emergency_refused.clone();
        for n in d.numbers.values_mut() {
            match n.emergency_status.as_str() {
                "provisioning" => {
                    if refused.contains(&n.phone_number) {
                        n.emergency_status = "provisioning-failed".into();
                        n.emergency_enabled = false;
                    } else {
                        n.emergency_status = "active".into();
                    }
                }
                "deprovisioning" => {
                    n.emergency_status = "disabled".into();
                    n.emergency_address_id = None;
                }
                _ => {}
            }
        }
    }

    /// Answer the next `n` requests 429 (code 10011).
    pub fn throttle(&self, n: u32) {
        self.state.data.lock().unwrap().faults.throttle = n;
    }

    /// Answer the next request with `status`, Telnyx error `code` and
    /// `detail`.
    pub fn refuse_next(&self, status: u16, code: &str, detail: &str) {
        self.state.data.lock().unwrap().faults.refuse_next =
            Some((status, code.into(), detail.into()));
    }

    pub fn numbers(&self) -> Vec<TelnyxNumber> {
        self.state
            .data
            .lock()
            .unwrap()
            .numbers
            .values()
            .cloned()
            .collect()
    }

    pub fn number(&self, phone_number: &str) -> Option<TelnyxNumber> {
        self.numbers()
            .into_iter()
            .find(|n| n.phone_number == phone_number)
    }

    pub fn orders(&self) -> Vec<TelnyxOrder> {
        self.state
            .data
            .lock()
            .unwrap()
            .orders
            .values()
            .cloned()
            .collect()
    }

    /// The credential and FQDN connections, as stored.
    pub fn connections(&self) -> Vec<Value> {
        self.state
            .data
            .lock()
            .unwrap()
            .connections
            .values()
            .cloned()
            .collect()
    }

    /// The outbound voice profiles, as stored.
    pub fn profiles(&self) -> Vec<Value> {
        self.state
            .data
            .lock()
            .unwrap()
            .profiles
            .values()
            .cloned()
            .collect()
    }

    /// The FQDNs (an FQDN connection's inbound targets), as stored.
    pub fn fqdns(&self) -> Vec<Value> {
        self.state
            .data
            .lock()
            .unwrap()
            .fqdns
            .values()
            .cloned()
            .collect()
    }

    /// The addresses, as stored.
    pub fn addresses(&self) -> Vec<Value> {
        self.state
            .data
            .lock()
            .unwrap()
            .addresses
            .values()
            .cloned()
            .collect()
    }

    /// Every request answered, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.state.data.lock().unwrap().requests.clone()
    }
}

/// The connection kinds Telnyx keeps under `/v2/<kind>`.
const CONNECTION_KINDS: [&str; 2] = ["credential_connections", "fqdn_connections"];

async fn telnyx_route(
    State(s): State<Arc<TelnyxState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().to_string();
    let mut d = s.data.lock().unwrap();
    d.requests.push((method.to_string(), path.clone()));
    if d.faults.throttle > 0 {
        d.faults.throttle -= 1;
        return telnyx_error(429, "10011", "Too many requests", "Rate limit exceeded.");
    }
    if let Some((status, code, detail)) = d.faults.refuse_next.take() {
        return telnyx_error(status, &code, "Refused", &detail);
    }
    let authorized = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        == Some(s.api_key.as_str());
    if !authorized {
        return telnyx_error(
            401,
            "10009",
            "Authentication failed",
            "The API key provided is invalid.",
        );
    }
    let q = query(&uri);
    let b: Value = if body.is_empty() {
        Value::Object(Map::new())
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => return telnyx_error(400, "10015", "Bad request", "The body is not JSON."),
        }
    };
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    let m = method.as_str();
    let text = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);

    match (m, segs.as_slice()) {
        ("GET", ["v2", "balance"]) => Json(json!({"data": {
            "record_type": "balance", "balance": "100.00", "available_credit": "100.00", "currency": "USD",
        }}))
        .into_response(),

        ("GET", ["v2", "available_phone_numbers"]) => {
            let country = first(&q, "filter[country_code]").unwrap_or("US");
            let kind = first(&q, "filter[phone_number_type]");
            let ndc = first(&q, "filter[national_destination_code]");
            let contains = first(&q, "filter[phone_number][contains]");
            let locality = first(&q, "filter[locality]");
            let limit: usize = first(&q, "filter[limit]").and_then(|s| s.parse().ok()).unwrap_or(20);
            let found: Vec<Value> = d
                .available
                .iter()
                .filter(|a| a.country_code == country)
                .filter(|a| kind.is_none_or(|k| a.phone_number_type == k))
                .filter(|a| ndc.is_none_or(|c| a.phone_number.starts_with(&format!("+1{c}"))))
                .filter(|a| contains.is_none_or(|c| a.phone_number.contains(c)))
                .filter(|a| locality.is_none_or(|l| a.locality.eq_ignore_ascii_case(l)))
                .take(limit)
                .map(|a| {
                    json!({
                        "record_type": "available_phone_number",
                        "phone_number": a.phone_number,
                        "phone_number_type": a.phone_number_type,
                        "reservable": true,
                        "quickship": true,
                        "best_effort": false,
                        "cost_information": {
                            "upfront_cost": a.upfront_cost,
                            "monthly_cost": a.monthly_cost,
                            "currency": "USD",
                        },
                        "features": [{"name": "voice"}, {"name": "sms"}, {"name": "emergency"}],
                        "region_information": [
                            {"region_type": "location", "region_name": a.locality},
                            {"region_type": "state", "region_name": a.administrative_area},
                            {"region_type": "country_code", "region_name": a.country_code},
                        ],
                    })
                })
                .collect();
            Json(json!({"data": found, "metadata": {"total_results": found.len()}})).into_response()
        }

        ("POST", ["v2", "number_orders"]) => {
            let wanted: Vec<String> = b["phone_numbers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| text(p, "phone_number"))
                .collect();
            if wanted.is_empty() {
                return telnyx_error(422, "10015", "Invalid phone_numbers", "No phone numbers given.");
            }
            for p in &wanted {
                if !d.available.iter().any(|a| &a.phone_number == p) {
                    return telnyx_error(
                        422,
                        "85001",
                        "Number not available",
                        &format!("{p} is not available."),
                    );
                }
            }
            let connection_id = text(&b, "connection_id");
            if let Some(c) = &connection_id {
                if !d.connections.contains_key(c) {
                    return telnyx_error(422, "10015", "Invalid connection_id", "No such connection.");
                }
            }
            let order = TelnyxOrder {
                id: telnyx_id(),
                status: "pending".into(),
                phone_numbers: wanted,
                connection_id,
                customer_reference: text(&b, "customer_reference"),
            };
            let body = order.json(&d.numbers);
            d.orders.insert(order.id.clone(), order);
            Json(json!({"data": body})).into_response()
        }
        ("GET", ["v2", "number_orders", id]) => match d.orders.get(*id) {
            Some(o) => Json(json!({"data": o.json(&d.numbers)})).into_response(),
            None => telnyx_not_found(),
        },

        ("GET", ["v2", "phone_numbers"]) => {
            let wanted = first(&q, "filter[phone_number]");
            let on = first(&q, "filter[connection_id]");
            let items: Vec<Value> = d
                .numbers
                .values()
                .filter(|n| wanted.is_none_or(|p| n.phone_number == p))
                .filter(|n| on.is_none_or(|c| n.connection_id.as_deref() == Some(c)))
                .map(|n| n.json())
                .collect();
            Json(telnyx_page(items, &q)).into_response()
        }
        (_, ["v2", "phone_numbers", id, rest @ ..]) => {
            let id = id.to_string();
            if !d.numbers.contains_key(&id) {
                return telnyx_not_found();
            }
            match (m, rest) {
                ("GET", []) => Json(json!({"data": d.numbers[&id].json()})).into_response(),
                ("DELETE", []) => {
                    let n = d.numbers.remove(&id).unwrap();
                    Json(json!({"data": n.json()})).into_response()
                }
                ("PATCH", []) => {
                    if let Some(c) = b.get("connection_id") {
                        if let Some(c) = c.as_str() {
                            if !d.connections.contains_key(c) {
                                return telnyx_error(
                                    422,
                                    "10015",
                                    "Invalid connection_id",
                                    "No such connection.",
                                );
                            }
                        }
                    }
                    let n = d.numbers.get_mut(&id).unwrap();
                    if let Some(c) = b.get("connection_id") {
                        n.connection_id = c.as_str().map(String::from);
                    }
                    if let Some(r) = b.get("customer_reference") {
                        n.customer_reference = r.as_str().map(String::from);
                    }
                    if let Some(tags) = b.get("tags").and_then(|t| t.as_array()) {
                        n.tags = tags.iter().filter_map(|t| t.as_str().map(String::from)).collect();
                    }
                    Json(json!({"data": n.json()})).into_response()
                }
                ("GET", ["voice"]) => Json(json!({"data": d.numbers[&id].voice_json()})).into_response(),
                ("PATCH", ["voice"]) => {
                    let n = d.numbers.get_mut(&id).unwrap();
                    if let Some(c) = b.get("cnam_listing") {
                        if let Some(details) = c.get("cnam_listing_details").and_then(|v| v.as_str()) {
                            let ok = details.len() <= 15
                                && details.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == ' ');
                            if !ok {
                                return telnyx_error(
                                    422,
                                    "10015",
                                    "Invalid cnam_listing_details",
                                    "At most 15 letters, digits and spaces.",
                                );
                            }
                            n.cnam_listing_details = Some(details.into());
                        }
                        if let Some(on) = c.get("cnam_listing_enabled").and_then(|v| v.as_bool()) {
                            n.cnam_listing_enabled = on;
                        }
                    }
                    Json(json!({"data": n.voice_json()})).into_response()
                }
                ("POST", ["actions", "enable_emergency"]) => {
                    let enabled = b.get("emergency_enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                    let address = text(&b, "emergency_address_id");
                    if enabled && !address.as_ref().is_some_and(|a| d.addresses.contains_key(a)) {
                        return telnyx_error(
                            422,
                            "10015",
                            "Invalid emergency_address_id",
                            "An emergency address is required.",
                        );
                    }
                    let n = d.numbers.get_mut(&id).unwrap();
                    if enabled {
                        n.emergency_enabled = true;
                        n.emergency_address_id = address;
                        n.emergency_status = "provisioning".into();
                    } else {
                        n.emergency_enabled = false;
                        n.emergency_status = "deprovisioning".into();
                    }
                    Json(json!({"data": n.json()})).into_response()
                }
                _ => telnyx_not_found(),
            }
        }

        ("GET", ["v2", kind]) if CONNECTION_KINDS.contains(kind) => {
            let items: Vec<Value> = d
                .connections
                .values()
                .filter(|c| c["record_type"] == kind.trim_end_matches('s'))
                .cloned()
                .collect();
            Json(telnyx_page(items, &q)).into_response()
        }
        ("POST", ["v2", kind]) if CONNECTION_KINDS.contains(kind) => {
            if text(&b, "connection_name").is_none() {
                return telnyx_error(422, "10015", "Invalid connection_name", "connection_name is required.");
            }
            if *kind == "credential_connections"
                && (text(&b, "user_name").is_none() || text(&b, "password").is_none())
            {
                return telnyx_error(
                    422,
                    "10015",
                    "Invalid credentials",
                    "user_name and password are required.",
                );
            }
            if b.get("encrypted_media").and_then(|v| v.as_str()) == Some("SRTP")
                && b.get("transport_protocol").and_then(|v| v.as_str()) != Some("TLS")
            {
                return telnyx_error(
                    422,
                    "10015",
                    "Invalid encrypted_media",
                    "SRTP requires the TLS transport.",
                );
            }
            let id = telnyx_id();
            let mut c = b.clone();
            c["id"] = json!(id);
            c["record_type"] = json!(kind.trim_end_matches('s'));
            c["active"] = json!(true);
            c["created_at"] = json!(now());
            d.connections.insert(id, c.clone());
            (StatusCode::CREATED, Json(json!({"data": c}))).into_response()
        }
        (_, ["v2", kind, id]) if CONNECTION_KINDS.contains(kind) => {
            let id = id.to_string();
            let Some(c) = d.connections.get(&id) else {
                return telnyx_not_found();
            };
            if c["record_type"] != kind.trim_end_matches('s') {
                return telnyx_not_found();
            }
            match m {
                "GET" => Json(json!({"data": c})).into_response(),
                "PATCH" => {
                    let c = d.connections.get_mut(&id).unwrap();
                    merge(c, &b);
                    c["id"] = json!(id);
                    Json(json!({"data": c.clone()})).into_response()
                }
                "DELETE" => {
                    if d.numbers.values().any(|n| n.connection_id.as_deref() == Some(&id)) {
                        return telnyx_error(
                            422,
                            "10015",
                            "Connection in use",
                            "Phone numbers are assigned to this connection.",
                        );
                    }
                    let c = d.connections.remove(&id).unwrap();
                    d.fqdns.retain(|_, f| f["connection_id"] != json!(id));
                    Json(json!({"data": c})).into_response()
                }
                _ => telnyx_not_found(),
            }
        }

        ("GET", ["v2", "outbound_voice_profiles"]) => {
            let items: Vec<Value> = d.profiles.values().cloned().collect();
            Json(telnyx_page(items, &q)).into_response()
        }
        ("POST", ["v2", "outbound_voice_profiles"]) => {
            if text(&b, "name").is_none() {
                return telnyx_error(422, "10015", "Invalid name", "name is required.");
            }
            let id = telnyx_id();
            let mut p = b.clone();
            p["id"] = json!(id);
            p["record_type"] = json!("outbound_voice_profile");
            if p.get("whitelisted_destinations").is_none() {
                p["whitelisted_destinations"] = json!(["US", "CA"]);
            }
            d.profiles.insert(id, p.clone());
            (StatusCode::CREATED, Json(json!({"data": p}))).into_response()
        }
        (_, ["v2", "outbound_voice_profiles", id]) => {
            let id = id.to_string();
            if !d.profiles.contains_key(&id) {
                return telnyx_not_found();
            }
            match m {
                "GET" => Json(json!({"data": d.profiles[&id]})).into_response(),
                "PATCH" => {
                    let p = d.profiles.get_mut(&id).unwrap();
                    merge(p, &b);
                    p["id"] = json!(id);
                    Json(json!({"data": p.clone()})).into_response()
                }
                "DELETE" => {
                    let p = d.profiles.remove(&id).unwrap();
                    Json(json!({"data": p})).into_response()
                }
                _ => telnyx_not_found(),
            }
        }

        ("GET", ["v2", "fqdns"]) => {
            let on = first(&q, "filter[connection_id]");
            let items: Vec<Value> = d
                .fqdns
                .values()
                .filter(|f| on.is_none_or(|c| f["connection_id"] == json!(c)))
                .cloned()
                .collect();
            Json(telnyx_page(items, &q)).into_response()
        }
        ("POST", ["v2", "fqdns"]) => {
            let Some(connection) = text(&b, "connection_id") else {
                return telnyx_error(422, "10015", "Invalid connection_id", "connection_id is required.");
            };
            match d.connections.get(&connection) {
                Some(c) if c["record_type"] == "fqdn_connection" => {}
                _ => return telnyx_error(422, "10015", "Invalid connection_id", "No such FQDN connection."),
            }
            let Some(fqdn) = text(&b, "fqdn") else {
                return telnyx_error(422, "10015", "Invalid fqdn", "fqdn is required.");
            };
            let id = telnyx_id();
            let f = json!({
                "id": id,
                "record_type": "fqdn",
                "connection_id": connection,
                "fqdn": fqdn,
                "port": b.get("port").and_then(|p| p.as_u64()).unwrap_or(5060),
                "dns_record_type": text(&b, "dns_record_type").unwrap_or_else(|| "a".into()),
            });
            d.fqdns.insert(id, f.clone());
            (StatusCode::CREATED, Json(json!({"data": f}))).into_response()
        }
        ("DELETE", ["v2", "fqdns", id]) => match d.fqdns.remove(*id) {
            Some(f) => Json(json!({"data": f})).into_response(),
            None => telnyx_not_found(),
        },

        ("GET", ["v2", "addresses"]) => {
            let items: Vec<Value> = d.addresses.values().cloned().collect();
            Json(telnyx_page(items, &q)).into_response()
        }
        ("POST", ["v2", "addresses"]) => {
            for key in [
                "first_name",
                "last_name",
                "business_name",
                "street_address",
                "locality",
                "country_code",
            ] {
                if text(&b, key).is_none() {
                    return telnyx_error(422, "10015", &format!("Invalid {key}"), &format!("{key} is required."));
                }
            }
            let id = telnyx_id();
            let mut a = b.clone();
            a["id"] = json!(id);
            a["record_type"] = json!("address");
            d.addresses.insert(id, a.clone());
            Json(json!({"data": a})).into_response()
        }
        ("DELETE", ["v2", "addresses", id]) => {
            if d.numbers.values().any(|n| n.emergency_address_id.as_deref() == Some(*id)) {
                return telnyx_error(422, "10015", "Address in use", "The address is in use for emergency calling.");
            }
            match d.addresses.remove(*id) {
                Some(a) => Json(json!({"data": a})).into_response(),
                None => telnyx_not_found(),
            }
        }
        _ => telnyx_not_found(),
    }
}
