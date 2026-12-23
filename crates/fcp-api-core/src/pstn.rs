//! Cloud PSTN providers (`docs/CLOUD_PSTN_PROVIDERS.md` §2–§3): what FCP
//! asks of Twilio and Telnyx, behind one trait.
//!
//! - **Twilio**: the 2010-04-01 API (account, numbers, addresses, credential
//!   lists), Elastic SIP Trunking and Pricing, under Basic auth with the
//!   account SID and Auth Token or an API key and secret.
//! - **Telnyx**: API v2 under a bearer key. A connection is an FQDN
//!   connection (inbound to FCP's edge without a registration, outbound by
//!   digest credentials) with an outbound voice profile limiting where it
//!   may call (Q3, Q6).
//!
//! A refusal is reported in the provider's own words, never matched on its
//! code: the codes are not all documented. A 429 is waited out and retried
//! a few times before it is reported.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use fcp_core::pstn::{PstnCredentials, PstnProviderKind};
use fcp_core::PstnProvidersConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The most a provider's API is waited for.
const TIMEOUT: Duration = Duration::from_secs(20);
/// How many times a throttled request is tried again.
const RETRIES: u32 = 3;
/// Twilio's termination domains.
const TWILIO_TERMINATION: &str = "pstn.twilio.com";
/// Telnyx's termination host.
const TELNYX_TERMINATION: &str = "sip.telnyx.com";

/// Why a provider refused, or could not be asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PstnError {
    /// The provider's HTTP status; none when it could not be reached.
    pub status: Option<u16>,
    /// What went wrong, in the provider's words and naming it.
    pub message: String,
}

impl PstnError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            status: None,
            message: message.into(),
        }
    }

    /// The provider refused the credentials themselves.
    pub fn refused_credentials(&self) -> bool {
        matches!(self.status, Some(401 | 403))
    }

    /// The provider has no such thing.
    pub fn not_found(&self) -> bool {
        self.status == Some(404)
    }
}

impl std::fmt::Display for PstnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PstnError {}

/// What a check of the account found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PstnAccountInfo {
    /// The account's name at the provider.
    pub name: Option<String>,
    /// Its balance, where the provider says.
    pub balance: Option<String>,
    pub currency: Option<String>,
}

/// A kind of number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NumberKind {
    Local,
    TollFree,
    Mobile,
}

/// What to search for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberSearch {
    /// ISO 3166 alpha-2.
    pub country: String,
    pub kind: NumberKind,
    pub area_code: Option<String>,
    pub contains: Option<String>,
    pub locality: Option<String>,
    pub limit: usize,
}

/// What buying a number asks for beside money (§3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddressRequirement {
    None,
    /// An address anywhere.
    Any,
    /// An address in the number's country.
    Local,
    /// An address outside the number's country.
    Foreign,
}

/// A number for sale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Candidate {
    /// E.164 with its `+`.
    pub phone_number: String,
    pub kind: NumberKind,
    pub locality: Option<String>,
    pub region: Option<String>,
    pub address_required: AddressRequirement,
    pub monthly_cost: Option<String>,
    pub upfront_cost: Option<String>,
    pub currency: Option<String>,
}

/// Numbers to buy, and what to buy them with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Purchase {
    pub numbers: Vec<String>,
    /// The connection to attach them to as they are bought.
    pub connection: Option<ConnectionRef>,
    /// The provider's address, where a number needs one.
    pub address_id: Option<String>,
    /// A regulatory bundle or requirement group already approved there.
    pub bundle_id: Option<String>,
    /// The tenant, as the provider's console shows it.
    pub reference: Option<String>,
}

/// Where a bought number stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NumberState {
    /// On the account, with the provider's id for it.
    Active {
        id: String,
    },
    /// Ordered, not yet delivered.
    Ordering,
    Failed {
        reason: String,
    },
}

/// One number of a purchase or an order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bought {
    pub phone_number: String,
    pub state: NumberState,
}

/// What a purchase came to: each number, and the order to follow where the
/// provider delivers later (Telnyx).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOutcome {
    pub order_id: Option<String>,
    pub numbers: Vec<Bought>,
}

/// An order's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderState {
    Pending,
    Success,
    Failure,
}

/// Where an order stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderStatus {
    pub state: OrderState,
    pub numbers: Vec<Bought>,
}

/// Where a number's emergency registration stands (§3.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "reason", rename_all = "snake_case")]
pub enum EmergencyStatus {
    Unregistered,
    Registering,
    Registered,
    /// The old address is being cleared before a new one can be set.
    Unregistering,
    Failed(String),
}

/// A number the account holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderNumber {
    /// Twilio's `PN…`, Telnyx's id.
    pub id: String,
    pub phone_number: String,
    /// The trunk or connection it is on.
    pub attached_to: Option<String>,
    /// Where it rings when on no trunk (a Twilio voice URL or app).
    pub rings_elsewhere: Option<String>,
    /// The friendly name or customer reference.
    pub reference: Option<String>,
    pub emergency: EmergencyStatus,
}

/// The provider's half of a connection, by the ids of what was made: for
/// Twilio `trunk_sid` and `credential_list_sid`, for Telnyx
/// `connection_id` and `outbound_voice_profile_id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionRef {
    pub ids: BTreeMap<String, String>,
}

impl ConnectionRef {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.ids.get(key).map(String::as_str)
    }

    fn with(mut self, key: &str, value: &str) -> Self {
        self.ids.insert(key.into(), value.into());
        self
    }
}

/// What a connection should be (§3.2).
#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionSpec {
    /// `fcp-<id>`: the provider's name for it, and Twilio's domain.
    pub name: String,
    /// FCP's SIP edge, in order (`sip:host:port;transport=tls`).
    pub edge_uris: Vec<String>,
    /// TLS and SRTP.
    pub tls: bool,
    /// The digest credentials FCP calls out with.
    pub username: String,
    pub password: String,
    /// Where it may call (Telnyx's outbound voice profile).
    pub allowed_countries: Vec<String>,
}

impl std::fmt::Debug for ConnectionSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionSpec")
            .field("name", &self.name)
            .field("edge_uris", &self.edge_uris)
            .field("tls", &self.tls)
            .field("username", &self.username)
            .field("allowed_countries", &self.allowed_countries)
            .finish()
    }
}

/// A connection as the provider has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionState {
    pub refs: ConnectionRef,
    /// Where FCP sends calls out (Twilio's trunk domain, `sip.telnyx.com`).
    pub termination_host: String,
    /// Where the provider sends calls in, as `host:port`.
    pub edges: Vec<String>,
    /// Whether `edges` is an order the provider tries them in (Twilio's
    /// priorities) rather than a set (Telnyx's FQDNs).
    pub edges_ordered: bool,
    pub tls: bool,
    /// The usernames it accepts from FCP (passwords are never read back).
    pub usernames: Vec<String>,
    /// Where it may call, where the provider keeps that on the connection.
    pub allowed_countries: Option<Vec<String>>,
}

/// An address for emergency calls, as the provider registers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmergencyAddress {
    /// Whose address it is (the business, or the person).
    pub name: String,
    pub street: String,
    pub city: String,
    /// State or province.
    pub region: String,
    pub postal_code: String,
    /// ISO 3166 alpha-2.
    pub country: String,
}

/// What registering an address came to: where it stands, and the
/// provider's id for the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmergencyRegistration {
    pub status: EmergencyStatus,
    pub address_id: Option<String>,
}

/// A provider, signed in as one account.
#[async_trait]
pub trait PstnProvider: Send + Sync {
    fn kind(&self) -> PstnProviderKind;

    /// Whether the credentials work, and what the account is.
    async fn check(&self) -> Result<PstnAccountInfo, PstnError>;

    /// Numbers for sale, with what buying each needs and its price.
    async fn search(&self, query: &NumberSearch) -> Result<Vec<Candidate>, PstnError>;

    /// Buy numbers: Twilio at once, Telnyx by an order followed with
    /// [`PstnProvider::order_status`].
    async fn buy(&self, purchase: &Purchase) -> Result<PurchaseOutcome, PstnError>;

    /// Where an order stands.
    async fn order_status(&self, order_id: &str) -> Result<OrderStatus, PstnError>;

    /// Every number the account holds.
    async fn list_numbers(&self) -> Result<Vec<ProviderNumber>, PstnError>;

    /// Put a number on the connection, taking it from wherever it rang.
    async fn attach(&self, number_id: &str, connection: &ConnectionRef) -> Result<(), PstnError>;

    /// Give a number back to the provider; one already gone is no error.
    async fn release(&self, number_id: &str) -> Result<(), PstnError>;

    /// Make the provider's half of a connection as `spec` says, reusing
    /// what `existing` names where it is still there; what it names.
    async fn ensure_connection(
        &self,
        spec: &ConnectionSpec,
        existing: Option<&ConnectionRef>,
    ) -> Result<ConnectionRef, PstnError>;

    /// The connection as the provider has it; none when it is gone.
    async fn describe_connection(
        &self,
        existing: &ConnectionRef,
    ) -> Result<Option<ConnectionState>, PstnError>;

    /// Take the provider's half of a connection away; what is already
    /// gone is no error.
    async fn remove_connection(&self, existing: &ConnectionRef) -> Result<(), PstnError>;

    /// Register `address` for the number's emergency calls. An address
    /// already registered is left alone; a different one is cleared first
    /// where the provider needs that (Twilio), and this is called again
    /// once [`PstnProvider::emergency_status`] says it is unregistered.
    async fn register_emergency(
        &self,
        number_id: &str,
        address: &EmergencyAddress,
    ) -> Result<EmergencyRegistration, PstnError>;

    /// Where the number's emergency registration stands.
    async fn emergency_status(&self, number_id: &str) -> Result<EmergencyStatus, PstnError>;

    /// List `cnam` as the number's caller name, or stop listing one; whether
    /// the provider lists names through its API at all (Twilio's needs a
    /// Trust Hub profile and stays manual, §6).
    async fn set_cnam(&self, number_id: &str, cnam: Option<&str>) -> Result<bool, PstnError>;
}

/// The provider for an account's credentials.
pub fn provider(
    config: &PstnProvidersConfig,
    credentials: &PstnCredentials,
) -> Box<dyn PstnProvider> {
    let http = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .unwrap_or_default();
    let trim = |s: &str| s.trim_end_matches('/').to_string();
    match credentials {
        PstnCredentials::Twilio {
            account_sid,
            api_key_sid,
            secret,
        } => Box::new(Twilio {
            http: Http {
                client: http,
                kind: PstnProviderKind::Twilio,
            },
            api: trim(&config.twilio_api_url),
            trunking: trim(&config.twilio_trunking_url),
            pricing: trim(&config.twilio_pricing_url),
            account_sid: account_sid.clone(),
            user: api_key_sid.clone().unwrap_or_else(|| account_sid.clone()),
            secret: secret.clone(),
        }),
        PstnCredentials::Telnyx { api_key } => Box::new(Telnyx {
            http: Http {
                client: http,
                kind: PstnProviderKind::Telnyx,
            },
            base: format!("{}/v2", trim(&config.telnyx_api_url)),
            api_key: api_key.clone(),
        }),
    }
}

/// Where the provider differs from what the connection should be, each
/// difference named (§3.2 drift). Empty when it does not.
pub fn drift(spec: &ConnectionSpec, state: &ConnectionState) -> Vec<String> {
    let mut found = Vec::new();
    let mut wanted: Vec<String> = spec.edge_uris.iter().filter_map(|u| edge_key(u)).collect();
    let mut have = state.edges.clone();
    if !state.edges_ordered {
        wanted.sort();
        have.sort();
    }
    if wanted != have {
        found.push(format!(
            "Calls in go to {}, not {}",
            list_or_nothing(&state.edges),
            list_or_nothing(&wanted)
        ));
    }
    if spec.tls != state.tls {
        found.push(if spec.tls {
            "TLS and SRTP are off at the provider".to_string()
        } else {
            "The provider asks for TLS and SRTP".to_string()
        });
    }
    if !state.usernames.contains(&spec.username) {
        found.push("The provider does not have FCP's credentials".to_string());
    }
    if let Some(allowed) = &state.allowed_countries {
        let mut have = allowed.clone();
        have.sort();
        let mut want = spec.allowed_countries.clone();
        want.sort();
        if have != want {
            found.push(format!(
                "Calls out may reach {}, not {}",
                list_or_nothing(&have),
                list_or_nothing(&want)
            ));
        }
    }
    found
}

fn list_or_nothing(items: &[String]) -> String {
    if items.is_empty() {
        "nothing".to_string()
    } else {
        items.join(", ")
    }
}

/// A SIP URI's `host:port`, lower case, the port its transport's default
/// when absent; whether it asks for TLS.
fn edge_parts(uri: &str) -> Option<(String, u16, bool)> {
    let rest = uri
        .strip_prefix("sips:")
        .map(|r| (r, true))
        .or_else(|| uri.strip_prefix("sip:").map(|r| (r, false)))?;
    let (rest, sips) = rest;
    let (hostport, params) = rest.split_once(';').unwrap_or((rest, ""));
    let hostport = hostport.rsplit_once('@').map_or(hostport, |(_, h)| h);
    let tls = sips
        || params
            .split(';')
            .any(|p| p.eq_ignore_ascii_case("transport=tls"));
    let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
        let (h, after) = v6.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => Some(p.parse::<u16>().ok()?),
            None => None,
        };
        (format!("[{h}]"), port)
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p.parse::<u16>().ok()?)),
            None => (hostport.to_string(), None),
        }
    };
    let port = port.unwrap_or(if tls { 5061 } else { 5060 });
    if host.is_empty() {
        return None;
    }
    Some((host.to_ascii_lowercase(), port, tls))
}

/// An edge URI as connections are compared: `host:port`.
pub fn edge_key(uri: &str) -> Option<String> {
    edge_parts(uri).map(|(h, p, _)| format!("{h}:{p}"))
}

fn same_text(a: Option<&str>, b: &str) -> bool {
    a.is_some_and(|a| a.trim().eq_ignore_ascii_case(b.trim()))
}

// ───────────────────────────── HTTP ─────────────────────────────

struct Http {
    client: reqwest::Client,
    kind: PstnProviderKind,
}

impl Http {
    /// Send, waiting out a 429 a few times; the body as JSON (null when
    /// empty), or the provider's refusal.
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Value, PstnError> {
        let name = self.kind.display_name();
        let mut attempt = 0;
        loop {
            let Some(this) = request.try_clone() else {
                return Err(PstnError::new(format!(
                    "{name}: the request cannot be sent"
                )));
            };
            let response = this
                .send()
                .await
                .map_err(|e| PstnError::new(format!("{name} could not be reached: {e}")))?;
            let status = response.status();
            if status.as_u16() == 429 && attempt < RETRIES {
                let wait = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(Duration::from_secs)
                    .unwrap_or_else(|| Duration::from_millis(250 << attempt))
                    .min(Duration::from_secs(5));
                attempt += 1;
                tokio::time::sleep(wait).await;
                continue;
            }
            let body = response
                .bytes()
                .await
                .map_err(|e| PstnError::new(format!("{name}'s answer could not be read: {e}")))?;
            if status.is_success() {
                if body.is_empty() {
                    return Ok(Value::Null);
                }
                return serde_json::from_slice(&body)
                    .map_err(|e| PstnError::new(format!("{name}'s answer is not JSON: {e}")));
            }
            return Err(PstnError {
                status: Some(status.as_u16()),
                message: format!("{name}: {}", refusal(self.kind, status.as_u16(), &body)),
            });
        }
    }
}

/// The provider's words for a refusal.
fn refusal(kind: PstnProviderKind, status: u16, body: &[u8]) -> String {
    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let said = match kind {
        PstnProviderKind::Twilio => value["message"].as_str().map(String::from),
        PstnProviderKind::Telnyx => value["errors"][0]["detail"]
            .as_str()
            .or_else(|| value["errors"][0]["title"].as_str())
            .map(String::from),
    };
    said.filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("refused ({status})"))
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
}

// ───────────────────────────── Twilio ─────────────────────────────

struct Twilio {
    http: Http,
    api: String,
    trunking: String,
    pricing: String,
    account_sid: String,
    user: String,
    secret: String,
}

impl Twilio {
    /// A URL under the account in the 2010-04-01 API.
    fn account(&self, rest: &str) -> String {
        format!(
            "{}/2010-04-01/Accounts/{}{rest}",
            self.api, self.account_sid
        )
    }

    fn trunk(&self, rest: &str) -> String {
        format!("{}/v1/Trunks{rest}", self.trunking)
    }

    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .client
            .get(url)
            .basic_auth(&self.user, Some(&self.secret))
    }

    fn post(&self, url: &str, form: &[(&str, &str)]) -> reqwest::RequestBuilder {
        self.http
            .client
            .post(url)
            .basic_auth(&self.user, Some(&self.secret))
            .form(form)
    }

    fn delete(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .client
            .delete(url)
            .basic_auth(&self.user, Some(&self.secret))
    }

    /// Send; a 404 as none.
    async fn maybe(&self, request: reqwest::RequestBuilder) -> Result<Option<Value>, PstnError> {
        match self.http.send(request).await {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.not_found() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// An API key's check. A Standard key may not read the account itself
    /// (`/Accounts`), so it is checked on what FCP does with it: Elastic SIP
    /// trunks and the account's numbers. A Restricted key cannot pass: Twilio
    /// has no permissions for the trunking API.
    async fn check_key(&self) -> Result<PstnAccountInfo, PstnError> {
        let key = self.user.clone();
        let refused = |what: &'static str| {
            let key = key.clone();
            move |e: PstnError| {
                if e.refused_credentials() {
                    PstnError {
                        status: e.status,
                        message: format!(
                            "{}. The API key {key} was refused {what}: check its secret, and that it \
                             is a Standard key (a Restricted key cannot manage Elastic SIP trunks)",
                            e.message
                        ),
                    }
                } else {
                    e
                }
            }
        };
        self.http
            .send(self.get(&self.trunk("?PageSize=1")))
            .await
            .map_err(refused("Elastic SIP Trunking"))?;
        self.http
            .send(self.get(&self.account("/IncomingPhoneNumbers.json?PageSize=1")))
            .await
            .map_err(refused("the account's phone numbers"))?;
        Ok(PstnAccountInfo {
            name: None,
            balance: None,
            currency: None,
        })
    }

    /// Every item of a 2010-04-01 list, page by page.
    async fn all(&self, first: &str, key: &str) -> Result<Vec<Value>, PstnError> {
        let mut items = Vec::new();
        let mut url = Some(first.to_string());
        while let Some(at) = url.take() {
            let page = self.http.send(self.get(&at)).await?;
            if let Some(list) = page[key].as_array() {
                items.extend(list.iter().cloned());
            }
            url = page["next_page_uri"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map(|u| format!("{}{u}", self.api));
        }
        Ok(items)
    }

    fn emergency_of(number: &Value) -> EmergencyStatus {
        match number["emergency_address_status"].as_str().unwrap_or("") {
            "pending-registration" => EmergencyStatus::Registering,
            "registered" => EmergencyStatus::Registered,
            "registration-failure" => {
                EmergencyStatus::Failed("Twilio refused the emergency address".to_string())
            }
            "pending-unregistration" => EmergencyStatus::Unregistering,
            _ => EmergencyStatus::Unregistered,
        }
    }

    fn number_of(v: &Value) -> Option<ProviderNumber> {
        let phone_number = text(v, "phone_number")?;
        let reference = text(v, "friendly_name").filter(|n| n != &phone_number);
        Some(ProviderNumber {
            id: text(v, "sid")?,
            attached_to: text(v, "trunk_sid"),
            rings_elsewhere: text(v, "voice_application_sid").or_else(|| text(v, "voice_url")),
            reference,
            emergency: Self::emergency_of(v),
            phone_number,
        })
    }

    /// The monthly price of each number type in a country, by Twilio's
    /// type name squashed (`local`, `tollfree`, `mobile`), and the
    /// currency. Pricing is a convenience: a failure gives no prices.
    async fn prices(&self, country: &str) -> (BTreeMap<String, String>, Option<String>) {
        let url = format!("{}/v1/PhoneNumbers/Countries/{country}", self.pricing);
        let Ok(v) = self.http.send(self.get(&url)).await else {
            return (BTreeMap::new(), None);
        };
        let prices = v["phone_number_prices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let kind = text(p, "number_type")?
                    .to_ascii_lowercase()
                    .replace([' ', '_', '-'], "");
                let price = text(p, "current_price").or_else(|| text(p, "base_price"))?;
                Some((kind, price))
            })
            .collect();
        (prices, text(&v, "price_unit"))
    }
}

#[async_trait]
impl PstnProvider for Twilio {
    fn kind(&self) -> PstnProviderKind {
        PstnProviderKind::Twilio
    }

    async fn check(&self) -> Result<PstnAccountInfo, PstnError> {
        if self.user != self.account_sid {
            return self.check_key().await;
        }
        let v = self.http.send(self.get(&self.account(".json"))).await?;
        match v["status"].as_str() {
            Some("active") | None => {}
            Some(other) => {
                return Err(PstnError {
                    status: Some(403),
                    message: format!("Twilio: the account is {other}"),
                })
            }
        }
        Ok(PstnAccountInfo {
            name: text(&v, "friendly_name"),
            balance: None,
            currency: None,
        })
    }

    async fn search(&self, query: &NumberSearch) -> Result<Vec<Candidate>, PstnError> {
        let (segment, price_key) = match query.kind {
            NumberKind::Local => ("Local", "local"),
            NumberKind::TollFree => ("TollFree", "tollfree"),
            NumberKind::Mobile => ("Mobile", "mobile"),
        };
        let country = query.country.to_ascii_uppercase();
        let limit = query.limit.clamp(1, 50).to_string();
        let mut params: Vec<(&str, &str)> = vec![("PageSize", &limit)];
        if let Some(a) = &query.area_code {
            params.push(("AreaCode", a));
        }
        if let Some(c) = &query.contains {
            params.push(("Contains", c));
        }
        if let Some(l) = &query.locality {
            params.push(("InLocality", l));
        }
        let url = self.account(&format!("/AvailablePhoneNumbers/{country}/{segment}.json"));
        let v = self.http.send(self.get(&url).query(&params)).await?;
        let (prices, currency) = self.prices(&country).await;
        let price = prices.get(price_key).cloned();
        Ok(v["available_phone_numbers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some(Candidate {
                    phone_number: text(a, "phone_number")?,
                    kind: query.kind,
                    locality: text(a, "locality"),
                    region: text(a, "region"),
                    address_required: match a["address_requirements"].as_str().unwrap_or("none") {
                        "any" => AddressRequirement::Any,
                        "local" => AddressRequirement::Local,
                        "foreign" => AddressRequirement::Foreign,
                        _ => AddressRequirement::None,
                    },
                    monthly_cost: price.clone(),
                    upfront_cost: None,
                    currency: price.as_ref().and(currency.clone()),
                })
            })
            .collect())
    }

    async fn buy(&self, purchase: &Purchase) -> Result<PurchaseOutcome, PstnError> {
        let url = self.account("/IncomingPhoneNumbers.json");
        let mut numbers = Vec::new();
        for wanted in &purchase.numbers {
            let mut form: Vec<(&str, &str)> = vec![("PhoneNumber", wanted)];
            if let Some(trunk) = purchase
                .connection
                .as_ref()
                .and_then(|c| c.get("trunk_sid"))
            {
                form.push(("TrunkSid", trunk));
            }
            if let Some(a) = &purchase.address_id {
                form.push(("AddressSid", a));
            }
            if let Some(b) = &purchase.bundle_id {
                form.push(("BundleSid", b));
            }
            if let Some(r) = &purchase.reference {
                form.push(("FriendlyName", r));
            }
            let state = match self.http.send(self.post(&url, &form)).await {
                Ok(v) => match text(&v, "sid") {
                    Some(id) => NumberState::Active { id },
                    None => NumberState::Failed {
                        reason: "Twilio did not say which number it sold".into(),
                    },
                },
                Err(e) => NumberState::Failed { reason: e.message },
            };
            numbers.push(Bought {
                phone_number: wanted.clone(),
                state,
            });
        }
        Ok(PurchaseOutcome {
            order_id: None,
            numbers,
        })
    }

    async fn order_status(&self, _order_id: &str) -> Result<OrderStatus, PstnError> {
        Err(PstnError::new(
            "Twilio sells numbers at once; it has no orders",
        ))
    }

    async fn list_numbers(&self) -> Result<Vec<ProviderNumber>, PstnError> {
        let first = self.account("/IncomingPhoneNumbers.json?PageSize=1000");
        Ok(self
            .all(&first, "incoming_phone_numbers")
            .await?
            .iter()
            .filter_map(Self::number_of)
            .collect())
    }

    async fn attach(&self, number_id: &str, connection: &ConnectionRef) -> Result<(), PstnError> {
        let trunk = connection
            .get("trunk_sid")
            .ok_or_else(|| PstnError::new("The connection has no Twilio trunk"))?;
        let url = self.account(&format!("/IncomingPhoneNumbers/{number_id}.json"));
        self.http
            .send(self.post(&url, &[("TrunkSid", trunk)]))
            .await?;
        Ok(())
    }

    async fn release(&self, number_id: &str) -> Result<(), PstnError> {
        let url = self.account(&format!("/IncomingPhoneNumbers/{number_id}.json"));
        self.maybe(self.delete(&url)).await?;
        Ok(())
    }

    async fn ensure_connection(
        &self,
        spec: &ConnectionSpec,
        existing: Option<&ConnectionRef>,
    ) -> Result<ConnectionRef, PstnError> {
        let secure = if spec.tls { "true" } else { "false" };
        // The trunk.
        let found = match existing.and_then(|e| e.get("trunk_sid")) {
            Some(sid) => {
                self.maybe(self.get(&self.trunk(&format!("/{sid}"))))
                    .await?
            }
            None => None,
        };
        let trunk = match found {
            Some(t) => {
                if t["secure"].as_bool() != Some(spec.tls) {
                    let sid = text(&t, "sid").unwrap_or_default();
                    self.http
                        .send(self.post(&self.trunk(&format!("/{sid}")), &[("Secure", secure)]))
                        .await?;
                }
                t
            }
            None => {
                let domain = format!("{}.{TWILIO_TERMINATION}", spec.name);
                self.http
                    .send(self.post(
                        &self.trunk(""),
                        &[
                            ("FriendlyName", &spec.name),
                            ("DomainName", &domain),
                            ("Secure", secure),
                        ],
                    ))
                    .await?
            }
        };
        let trunk_sid =
            text(&trunk, "sid").ok_or_else(|| PstnError::new("Twilio made a trunk with no SID"))?;

        // Origination: FCP's edge, in order.
        let urls = self
            .http
            .send(self.get(&self.trunk(&format!("/{trunk_sid}/OriginationUrls"))))
            .await?;
        let wanted: Vec<(String, u64)> = spec
            .edge_uris
            .iter()
            .enumerate()
            .map(|(i, u)| (u.clone(), 10 * (i as u64 + 1)))
            .collect();
        let have: Vec<(String, String, u64)> = urls["origination_urls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| {
                Some((
                    text(o, "sid")?,
                    text(o, "sip_url")?,
                    o["priority"].as_u64().unwrap_or(10),
                ))
            })
            .collect();
        for (sid, url, priority) in &have {
            if !wanted.iter().any(|(u, p)| u == url && p == priority) {
                self.maybe(
                    self.delete(&self.trunk(&format!("/{trunk_sid}/OriginationUrls/{sid}"))),
                )
                .await?;
            }
        }
        for (url, priority) in &wanted {
            if !have.iter().any(|(_, u, p)| u == url && p == priority) {
                let priority = priority.to_string();
                self.http
                    .send(self.post(
                        &self.trunk(&format!("/{trunk_sid}/OriginationUrls")),
                        &[
                            ("FriendlyName", &spec.name),
                            ("SipUrl", url),
                            ("Priority", &priority),
                            ("Weight", "10"),
                            ("Enabled", "true"),
                        ],
                    ))
                    .await?;
            }
        }

        // The credential list FCP calls out with: the only termination
        // auth (Q3).
        let list = match existing.and_then(|e| e.get("credential_list_sid")) {
            Some(cl) => self
                .maybe(
                    self.get(&self.account(&format!("/SIP/CredentialLists/{cl}/Credentials.json"))),
                )
                .await?
                .map(|creds| (cl.to_string(), creds)),
            None => None,
        };
        let (list_sid, creds) = match list {
            Some(found) => found,
            None => {
                let made = self
                    .http
                    .send(self.post(
                        &self.account("/SIP/CredentialLists.json"),
                        &[("FriendlyName", &spec.name)],
                    ))
                    .await?;
                let sid = text(&made, "sid")
                    .ok_or_else(|| PstnError::new("Twilio made a credential list with no SID"))?;
                (sid, json!({"credentials": []}))
            }
        };
        let has_user = creds["credentials"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|c| c["username"].as_str() == Some(spec.username.as_str()));
        if !has_user {
            self.http
                .send(self.post(
                    &self.account(&format!("/SIP/CredentialLists/{list_sid}/Credentials.json")),
                    &[("Username", &spec.username), ("Password", &spec.password)],
                ))
                .await?;
        }
        let on_trunk = self
            .http
            .send(self.get(&self.trunk(&format!("/{trunk_sid}/CredentialLists"))))
            .await?;
        let associated = on_trunk["credential_lists"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|c| c["sid"].as_str() == Some(list_sid.as_str()));
        if !associated {
            self.http
                .send(self.post(
                    &self.trunk(&format!("/{trunk_sid}/CredentialLists")),
                    &[("CredentialListSid", &list_sid)],
                ))
                .await?;
        }
        Ok(ConnectionRef::default()
            .with("trunk_sid", &trunk_sid)
            .with("credential_list_sid", &list_sid))
    }

    async fn describe_connection(
        &self,
        existing: &ConnectionRef,
    ) -> Result<Option<ConnectionState>, PstnError> {
        let Some(sid) = existing.get("trunk_sid") else {
            return Ok(None);
        };
        let Some(trunk) = self
            .maybe(self.get(&self.trunk(&format!("/{sid}"))))
            .await?
        else {
            return Ok(None);
        };
        let urls = self
            .http
            .send(self.get(&self.trunk(&format!("/{sid}/OriginationUrls"))))
            .await?;
        let mut origination: Vec<(u64, String)> = urls["origination_urls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o["enabled"].as_bool() != Some(false))
            .filter_map(|o| Some((o["priority"].as_u64().unwrap_or(10), text(o, "sip_url")?)))
            .collect();
        origination.sort();
        let on_trunk = self
            .http
            .send(self.get(&self.trunk(&format!("/{sid}/CredentialLists"))))
            .await?;
        let lists: Vec<String> = on_trunk["credential_lists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| text(c, "sid"))
            .collect();
        let mut usernames = Vec::new();
        for cl in &lists {
            if let Some(creds) = self
                .maybe(
                    self.get(&self.account(&format!("/SIP/CredentialLists/{cl}/Credentials.json"))),
                )
                .await?
            {
                usernames.extend(
                    creds["credentials"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| text(c, "username")),
                );
            }
        }
        Ok(Some(ConnectionState {
            refs: existing.clone(),
            termination_host: text(&trunk, "domain_name").unwrap_or_default(),
            edges: origination
                .iter()
                .filter_map(|(_, u)| edge_key(u))
                .collect(),
            edges_ordered: true,
            tls: trunk["secure"].as_bool().unwrap_or(false),
            usernames,
            allowed_countries: None,
        }))
    }

    async fn remove_connection(&self, existing: &ConnectionRef) -> Result<(), PstnError> {
        if let Some(sid) = existing.get("trunk_sid") {
            self.maybe(self.delete(&self.trunk(&format!("/{sid}"))))
                .await?;
        }
        if let Some(cl) = existing.get("credential_list_sid") {
            self.maybe(self.delete(&self.account(&format!("/SIP/CredentialLists/{cl}.json"))))
                .await?;
        }
        Ok(())
    }

    async fn register_emergency(
        &self,
        number_id: &str,
        address: &EmergencyAddress,
    ) -> Result<EmergencyRegistration, PstnError> {
        let number_url = self.account(&format!("/IncomingPhoneNumbers/{number_id}.json"));
        let number = self.http.send(self.get(&number_url)).await?;
        let addresses = self
            .all(&self.account("/Addresses.json?PageSize=1000"), "addresses")
            .await?;
        let matches = |a: &Value| {
            a["emergency_enabled"].as_bool() == Some(true)
                && same_text(a["street"].as_str(), &address.street)
                && same_text(a["city"].as_str(), &address.city)
                && same_text(a["postal_code"].as_str(), &address.postal_code)
                && same_text(a["iso_country"].as_str(), &address.country)
        };
        let status = Self::emergency_of(&number);
        if let Some(current) = text(&number, "emergency_address_sid") {
            if status == EmergencyStatus::Unregistering {
                return Ok(EmergencyRegistration {
                    status,
                    address_id: Some(current),
                });
            }
            let same = addresses
                .iter()
                .any(|a| a["sid"].as_str() == Some(current.as_str()) && matches(a));
            if same {
                return Ok(EmergencyRegistration {
                    status,
                    address_id: Some(current),
                });
            }
            // Twilio changes an address only by clearing the old one first.
            let cleared = self
                .http
                .send(self.post(&number_url, &[("EmergencyAddressSid", "")]))
                .await?;
            return Ok(EmergencyRegistration {
                status: Self::emergency_of(&cleared),
                address_id: None,
            });
        }
        let address_sid = match addresses.iter().find(|a| matches(a)) {
            Some(a) => text(a, "sid").unwrap_or_default(),
            None => {
                let made = self
                    .http
                    .send(self.post(
                        &self.account("/Addresses.json"),
                        &[
                            ("CustomerName", &address.name),
                            ("FriendlyName", &address.name),
                            ("Street", &address.street),
                            ("City", &address.city),
                            ("Region", &address.region),
                            ("PostalCode", &address.postal_code),
                            ("IsoCountry", &address.country),
                            ("EmergencyEnabled", "true"),
                        ],
                    ))
                    .await?;
                text(&made, "sid")
                    .ok_or_else(|| PstnError::new("Twilio made an address with no SID"))?
            }
        };
        let set = self
            .http
            .send(self.post(&number_url, &[("EmergencyAddressSid", &address_sid)]))
            .await?;
        Ok(EmergencyRegistration {
            status: Self::emergency_of(&set),
            address_id: Some(address_sid),
        })
    }

    async fn emergency_status(&self, number_id: &str) -> Result<EmergencyStatus, PstnError> {
        let url = self.account(&format!("/IncomingPhoneNumbers/{number_id}.json"));
        Ok(Self::emergency_of(&self.http.send(self.get(&url)).await?))
    }

    async fn set_cnam(&self, _number_id: &str, _cnam: Option<&str>) -> Result<bool, PstnError> {
        Ok(false)
    }
}

// ───────────────────────────── Telnyx ─────────────────────────────

struct Telnyx {
    http: Http,
    /// `https://api.telnyx.com/v2`.
    base: String,
    api_key: String,
}

impl Telnyx {
    fn url(&self, rest: &str) -> String {
        format!("{}{rest}", self.base)
    }

    fn request(&self, method: reqwest::Method, rest: &str) -> reqwest::RequestBuilder {
        self.http
            .client
            .request(method, self.url(rest))
            .bearer_auth(&self.api_key)
    }

    fn get(&self, rest: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::GET, rest)
    }

    /// Send; a 404 as none.
    async fn maybe(&self, request: reqwest::RequestBuilder) -> Result<Option<Value>, PstnError> {
        match self.http.send(request).await {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.not_found() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Every item of a list, page by page.
    async fn all(&self, rest: &str, filters: &[(&str, &str)]) -> Result<Vec<Value>, PstnError> {
        let mut items = Vec::new();
        let mut page = 1u64;
        loop {
            let number = page.to_string();
            let mut q: Vec<(&str, &str)> = vec![("page[size]", "250"), ("page[number]", &number)];
            q.extend_from_slice(filters);
            let v = self.http.send(self.get(rest).query(&q)).await?;
            if let Some(list) = v["data"].as_array() {
                items.extend(list.iter().cloned());
            }
            let pages = v["meta"]["total_pages"].as_u64().unwrap_or(1);
            if page >= pages {
                return Ok(items);
            }
            page += 1;
        }
    }

    fn emergency_of(number: &Value) -> EmergencyStatus {
        match number["emergency_status"].as_str().unwrap_or("") {
            "provisioning" => EmergencyStatus::Registering,
            "active" => EmergencyStatus::Registered,
            "deprovisioning" => EmergencyStatus::Unregistering,
            "provisioning-failed" => {
                EmergencyStatus::Failed("Telnyx refused the emergency address".to_string())
            }
            _ => EmergencyStatus::Unregistered,
        }
    }

    fn number_of(v: &Value) -> Option<ProviderNumber> {
        Some(ProviderNumber {
            id: text(v, "id")?,
            phone_number: text(v, "phone_number")?,
            attached_to: text(v, "connection_id"),
            rings_elsewhere: None,
            reference: text(v, "customer_reference"),
            emergency: Self::emergency_of(v),
        })
    }

    fn kind_name(kind: NumberKind) -> &'static str {
        match kind {
            NumberKind::Local => "local",
            NumberKind::TollFree => "toll_free",
            NumberKind::Mobile => "mobile",
        }
    }

    /// The connection's body as FCP wants it.
    fn connection_body(spec: &ConnectionSpec, profile_id: &str) -> Value {
        json!({
            "connection_name": spec.name,
            "active": true,
            "transport_protocol": if spec.tls { "TLS" } else { "UDP" },
            "encrypted_media": if spec.tls { json!("SRTP") } else { Value::Null },
            "user_name": spec.username,
            "password": spec.password,
            "inbound": {
                "dnis_number_format": "+e164",
                "ani_number_format": "+E.164",
            },
            "outbound": {"outbound_voice_profile_id": profile_id},
        })
    }
}

#[async_trait]
impl PstnProvider for Telnyx {
    fn kind(&self) -> PstnProviderKind {
        PstnProviderKind::Telnyx
    }

    async fn check(&self) -> Result<PstnAccountInfo, PstnError> {
        let v = self.http.send(self.get("/balance")).await?;
        let data = &v["data"];
        Ok(PstnAccountInfo {
            name: None,
            balance: text(data, "balance"),
            currency: text(data, "currency"),
        })
    }

    async fn search(&self, query: &NumberSearch) -> Result<Vec<Candidate>, PstnError> {
        let country = query.country.to_ascii_uppercase();
        let limit = query.limit.clamp(1, 50).to_string();
        let mut q: Vec<(&str, &str)> = vec![
            ("filter[country_code]", &country),
            ("filter[phone_number_type]", Self::kind_name(query.kind)),
            ("filter[limit]", &limit),
        ];
        if let Some(a) = &query.area_code {
            q.push(("filter[national_destination_code]", a));
        }
        if let Some(c) = &query.contains {
            q.push(("filter[phone_number][contains]", c));
        }
        if let Some(l) = &query.locality {
            q.push(("filter[locality]", l));
        }
        let v = self
            .http
            .send(self.get("/available_phone_numbers").query(&q))
            .await?;
        Ok(v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                let region = |kind: &str| {
                    a["region_information"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|r| r["region_type"].as_str() == Some(kind))
                        .and_then(|r| text(r, "region_name"))
                };
                let cost = &a["cost_information"];
                Some(Candidate {
                    phone_number: text(a, "phone_number")?,
                    kind: query.kind,
                    locality: region("location"),
                    region: region("state"),
                    address_required: AddressRequirement::None,
                    monthly_cost: text(cost, "monthly_cost"),
                    upfront_cost: text(cost, "upfront_cost"),
                    currency: text(cost, "currency"),
                })
            })
            .collect())
    }

    async fn buy(&self, purchase: &Purchase) -> Result<PurchaseOutcome, PstnError> {
        let mut body = json!({
            "phone_numbers": purchase
                .numbers
                .iter()
                .map(|p| json!({"phone_number": p}))
                .collect::<Vec<_>>(),
        });
        if let Some(c) = purchase
            .connection
            .as_ref()
            .and_then(|c| c.get("connection_id"))
        {
            body["connection_id"] = json!(c);
        }
        if let Some(r) = &purchase.reference {
            body["customer_reference"] = json!(r);
        }
        if let Some(g) = &purchase.bundle_id {
            body["requirement_group_id"] = json!(g);
        }
        let failed = |reason: &str| PurchaseOutcome {
            order_id: None,
            numbers: purchase
                .numbers
                .iter()
                .map(|p| Bought {
                    phone_number: p.clone(),
                    state: NumberState::Failed {
                        reason: reason.to_string(),
                    },
                })
                .collect(),
        };
        let v = match self
            .http
            .send(
                self.request(reqwest::Method::POST, "/number_orders")
                    .json(&body),
            )
            .await
        {
            Ok(v) => v,
            Err(e) => return Ok(failed(&e.message)),
        };
        let Some(order_id) = text(&v["data"], "id") else {
            return Ok(failed("Telnyx did not say which order it placed"));
        };
        Ok(PurchaseOutcome {
            order_id: Some(order_id),
            numbers: purchase
                .numbers
                .iter()
                .map(|p| Bought {
                    phone_number: p.clone(),
                    state: NumberState::Ordering,
                })
                .collect(),
        })
    }

    async fn order_status(&self, order_id: &str) -> Result<OrderStatus, PstnError> {
        let v = self
            .http
            .send(self.get(&format!("/number_orders/{order_id}")))
            .await?;
        let data = &v["data"];
        let state = match data["status"].as_str().unwrap_or("pending") {
            "success" => OrderState::Success,
            "failure" => OrderState::Failure,
            _ => OrderState::Pending,
        };
        let numbers = data["phone_numbers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                let phone_number = text(n, "phone_number")?;
                let state = match (n["status"].as_str().unwrap_or("pending"), text(n, "id")) {
                    ("success", Some(id)) => NumberState::Active { id },
                    ("failure", _) => NumberState::Failed {
                        reason: "Telnyx could not deliver the number".into(),
                    },
                    _ => NumberState::Ordering,
                };
                Some(Bought {
                    phone_number,
                    state,
                })
            })
            .collect();
        Ok(OrderStatus { state, numbers })
    }

    async fn list_numbers(&self) -> Result<Vec<ProviderNumber>, PstnError> {
        Ok(self
            .all("/phone_numbers", &[])
            .await?
            .iter()
            .filter_map(Self::number_of)
            .collect())
    }

    async fn attach(&self, number_id: &str, connection: &ConnectionRef) -> Result<(), PstnError> {
        let id = connection
            .get("connection_id")
            .ok_or_else(|| PstnError::new("The connection has no Telnyx connection"))?;
        self.http
            .send(
                self.request(
                    reqwest::Method::PATCH,
                    &format!("/phone_numbers/{number_id}"),
                )
                .json(&json!({"connection_id": id})),
            )
            .await?;
        Ok(())
    }

    async fn release(&self, number_id: &str) -> Result<(), PstnError> {
        self.maybe(self.request(
            reqwest::Method::DELETE,
            &format!("/phone_numbers/{number_id}"),
        ))
        .await?;
        Ok(())
    }

    async fn ensure_connection(
        &self,
        spec: &ConnectionSpec,
        existing: Option<&ConnectionRef>,
    ) -> Result<ConnectionRef, PstnError> {
        // The outbound voice profile: where it may call (Q6).
        let found = match existing.and_then(|e| e.get("outbound_voice_profile_id")) {
            Some(id) => {
                self.maybe(self.get(&format!("/outbound_voice_profiles/{id}")))
                    .await?
            }
            None => None,
        };
        let profile_id = match found {
            Some(p) => {
                let id = text(&p["data"], "id").unwrap_or_default();
                let mut have: Vec<String> = p["data"]["whitelisted_destinations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str().map(String::from))
                    .collect();
                have.sort();
                let mut want = spec.allowed_countries.clone();
                want.sort();
                if have != want {
                    self.http
                        .send(
                            self.request(
                                reqwest::Method::PATCH,
                                &format!("/outbound_voice_profiles/{id}"),
                            )
                            .json(&json!({"whitelisted_destinations": spec.allowed_countries})),
                        )
                        .await?;
                }
                id
            }
            None => {
                let made = self
                    .http
                    .send(
                        self.request(reqwest::Method::POST, "/outbound_voice_profiles")
                            .json(&json!({
                                "name": spec.name,
                                "traffic_type": "conversational",
                                "service_plan": "global",
                                "whitelisted_destinations": spec.allowed_countries,
                            })),
                    )
                    .await?;
                text(&made["data"], "id")
                    .ok_or_else(|| PstnError::new("Telnyx made a profile with no id"))?
            }
        };

        // The FQDN connection: calls in to FCP's edge, out by digest.
        let body = Self::connection_body(spec, &profile_id);
        let found = match existing.and_then(|e| e.get("connection_id")) {
            Some(id) => {
                self.maybe(self.get(&format!("/fqdn_connections/{id}")))
                    .await?
            }
            None => None,
        };
        let connection_id = match found {
            Some(c) => {
                let id = text(&c["data"], "id").unwrap_or_default();
                self.http
                    .send(
                        self.request(reqwest::Method::PATCH, &format!("/fqdn_connections/{id}"))
                            .json(&body),
                    )
                    .await?;
                id
            }
            None => {
                let made = self
                    .http
                    .send(
                        self.request(reqwest::Method::POST, "/fqdn_connections")
                            .json(&body),
                    )
                    .await?;
                text(&made["data"], "id")
                    .ok_or_else(|| PstnError::new("Telnyx made a connection with no id"))?
            }
        };

        // Its FQDNs: FCP's edge, in order.
        let have = self
            .all("/fqdns", &[("filter[connection_id]", &connection_id)])
            .await?;
        let wanted: Vec<(String, u16)> = spec
            .edge_uris
            .iter()
            .filter_map(|u| edge_parts(u).map(|(h, p, _)| (h, p)))
            .collect();
        let key = |f: &Value| {
            (
                f["fqdn"].as_str().unwrap_or("").to_ascii_lowercase(),
                f["port"].as_u64().unwrap_or(5060) as u16,
            )
        };
        for f in &have {
            if !wanted.contains(&key(f)) {
                if let Some(id) = text(f, "id") {
                    self.maybe(self.request(reqwest::Method::DELETE, &format!("/fqdns/{id}")))
                        .await?;
                }
            }
        }
        for (host, port) in &wanted {
            if !have.iter().any(|f| key(f) == (host.clone(), *port)) {
                self.http
                    .send(self.request(reqwest::Method::POST, "/fqdns").json(&json!({
                        "connection_id": connection_id,
                        "fqdn": host,
                        "port": port,
                        "dns_record_type": "a",
                    })))
                    .await?;
            }
        }
        Ok(ConnectionRef::default()
            .with("connection_id", &connection_id)
            .with("outbound_voice_profile_id", &profile_id))
    }

    async fn describe_connection(
        &self,
        existing: &ConnectionRef,
    ) -> Result<Option<ConnectionState>, PstnError> {
        let Some(id) = existing.get("connection_id") else {
            return Ok(None);
        };
        let Some(c) = self
            .maybe(self.get(&format!("/fqdn_connections/{id}")))
            .await?
        else {
            return Ok(None);
        };
        let c = &c["data"];
        let fqdns = self.all("/fqdns", &[("filter[connection_id]", id)]).await?;
        let edges = fqdns
            .iter()
            .map(|f| {
                format!(
                    "{}:{}",
                    f["fqdn"].as_str().unwrap_or("").to_ascii_lowercase(),
                    f["port"].as_u64().unwrap_or(5060)
                )
            })
            .collect();
        let profile = c["outbound"]["outbound_voice_profile_id"]
            .as_str()
            .or_else(|| existing.get("outbound_voice_profile_id"));
        let allowed_countries = match profile {
            Some(p) => self
                .maybe(self.get(&format!("/outbound_voice_profiles/{p}")))
                .await?
                .map(|v| {
                    v["data"]["whitelisted_destinations"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| c.as_str().map(String::from))
                        .collect()
                }),
            None => None,
        };
        Ok(Some(ConnectionState {
            refs: existing.clone(),
            termination_host: TELNYX_TERMINATION.to_string(),
            edges,
            edges_ordered: false,
            tls: c["transport_protocol"].as_str() == Some("TLS"),
            usernames: text(c, "user_name").into_iter().collect(),
            allowed_countries: Some(allowed_countries.unwrap_or_default()),
        }))
    }

    async fn remove_connection(&self, existing: &ConnectionRef) -> Result<(), PstnError> {
        if let Some(id) = existing.get("connection_id") {
            self.maybe(self.request(reqwest::Method::DELETE, &format!("/fqdn_connections/{id}")))
                .await?;
        }
        if let Some(id) = existing.get("outbound_voice_profile_id") {
            self.maybe(self.request(
                reqwest::Method::DELETE,
                &format!("/outbound_voice_profiles/{id}"),
            ))
            .await?;
        }
        Ok(())
    }

    async fn register_emergency(
        &self,
        number_id: &str,
        address: &EmergencyAddress,
    ) -> Result<EmergencyRegistration, PstnError> {
        let number = self
            .http
            .send(self.get(&format!("/phone_numbers/{number_id}")))
            .await?;
        let number = &number["data"];
        let addresses = self.all("/addresses", &[]).await?;
        let matches = |a: &Value| {
            same_text(a["street_address"].as_str(), &address.street)
                && same_text(a["locality"].as_str(), &address.city)
                && same_text(a["postal_code"].as_str(), &address.postal_code)
                && same_text(a["country_code"].as_str(), &address.country)
        };
        let status = Self::emergency_of(number);
        if let Some(current) = text(number, "emergency_address_id") {
            let same = addresses
                .iter()
                .any(|a| a["id"].as_str() == Some(current.as_str()) && matches(a));
            if same && number["emergency_enabled"].as_bool() == Some(true) {
                return Ok(EmergencyRegistration {
                    status,
                    address_id: Some(current),
                });
            }
        }
        let address_id = match addresses.iter().find(|a| matches(a)) {
            Some(a) => text(a, "id").unwrap_or_default(),
            None => {
                // Telnyx wants a person's name beside the business's: the
                // name's first word and the rest.
                let (first, last) = address
                    .name
                    .trim()
                    .split_once(' ')
                    .unwrap_or((address.name.trim(), address.name.trim()));
                let made = self
                    .http
                    .send(
                        self.request(reqwest::Method::POST, "/addresses")
                            .json(&json!({
                                "first_name": first,
                                "last_name": last.trim(),
                                "business_name": address.name,
                                "street_address": address.street,
                                "locality": address.city,
                                "administrative_area": address.region,
                                "postal_code": address.postal_code,
                                "country_code": address.country,
                            })),
                    )
                    .await?;
                text(&made["data"], "id")
                    .ok_or_else(|| PstnError::new("Telnyx made an address with no id"))?
            }
        };
        let set = self
            .http
            .send(
                self.request(
                    reqwest::Method::POST,
                    &format!("/phone_numbers/{number_id}/actions/enable_emergency"),
                )
                .json(&json!({
                    "emergency_enabled": true,
                    "emergency_address_id": address_id,
                })),
            )
            .await?;
        Ok(EmergencyRegistration {
            status: Self::emergency_of(&set["data"]),
            address_id: Some(address_id),
        })
    }

    async fn emergency_status(&self, number_id: &str) -> Result<EmergencyStatus, PstnError> {
        let v = self
            .http
            .send(self.get(&format!("/phone_numbers/{number_id}")))
            .await?;
        Ok(Self::emergency_of(&v["data"]))
    }

    async fn set_cnam(&self, number_id: &str, cnam: Option<&str>) -> Result<bool, PstnError> {
        let listing = match cnam {
            Some(name) => json!({"cnam_listing_enabled": true, "cnam_listing_details": name}),
            None => json!({"cnam_listing_enabled": false}),
        };
        self.http
            .send(
                self.request(
                    reqwest::Method::PATCH,
                    &format!("/phone_numbers/{number_id}/voice"),
                )
                .json(&json!({ "cnam_listing": listing })),
            )
            .await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_are_compared_by_host_and_port() {
        assert_eq!(
            edge_key("sip:SIP1.example.com:5061;transport=tls").as_deref(),
            Some("sip1.example.com:5061")
        );
        assert_eq!(
            edge_key("sip:sip1.example.com;transport=tls").as_deref(),
            Some("sip1.example.com:5061")
        );
        assert_eq!(
            edge_key("sip:sip1.example.com").as_deref(),
            Some("sip1.example.com:5060")
        );
        assert_eq!(
            edge_key("sips:edge.example.com").as_deref(),
            Some("edge.example.com:5061")
        );
        assert_eq!(edge_key("http://nope"), None);
    }

    fn spec() -> ConnectionSpec {
        ConnectionSpec {
            name: "fcp-1".into(),
            edge_uris: vec!["sip:a.example.com:5061;transport=tls".into()],
            tls: true,
            username: "fcp1".into(),
            password: "Secret123456".into(),
            allowed_countries: vec!["US".into(), "CA".into()],
        }
    }

    #[test]
    fn drift_names_each_difference() {
        let state = ConnectionState {
            refs: ConnectionRef::default(),
            termination_host: "x".into(),
            edges: vec!["a.example.com:5061".into()],
            edges_ordered: true,
            tls: true,
            usernames: vec!["fcp1".into()],
            allowed_countries: Some(vec!["CA".into(), "US".into()]),
        };
        assert!(drift(&spec(), &state).is_empty());
        let off = ConnectionState {
            edges: vec![],
            tls: false,
            usernames: vec![],
            allowed_countries: Some(vec!["US".into(), "GB".into()]),
            ..state
        };
        let found = drift(&spec(), &off);
        assert_eq!(found.len(), 4, "{found:?}");
        assert!(found[0].contains("go to nothing"));
        assert!(found[3].contains("GB"));
        assert!(!format!("{:?}", spec()).contains("Secret123456"));
    }
}
