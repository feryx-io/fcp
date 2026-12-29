//! Presence handler trait and SIP implementation for SUBSCRIBE/PUBLISH/NOTIFY.
//!
//! Contains:
//! - `PresenceHandler` trait — the abstract interface plugged into `SipMessageHandler`
//! - `SipPresenceHandler` — the concrete implementation wiring SIP signaling to
//!   `PresenceManager` from fcp-presence
//! - `extract_aor()` utility for parsing AOR from SIP URIs
//!
//! The handler intercepts:
//! - Out-of-dialog SUBSCRIBE for `event: presence` and `event: dialog` (BLF)
//! - PUBLISH for `event: presence` (RFC 3903)

use anyhow::Result;

/// Trait for handling SIP presence subscriptions, publications, and notifications.
///
/// Implementors handle the SIP signaling side of presence:
/// - Accept SUBSCRIBE requests, track watchers, send initial NOTIFY
/// - Accept PUBLISH requests, update presence state
/// - Send NOTIFY to all watchers when state changes
#[async_trait::async_trait]
pub trait PresenceHandler: Send + Sync {
    /// Whether the node takes presence now (`[presence] enabled`, live:
    /// `docs/LIVE_SETTINGS.md` L2). Off, SUBSCRIBE and PUBLISH for
    /// presence and dialog are answered as by a node without it.
    fn is_enabled(&self) -> bool {
        true
    }

    /// Handle an out-of-dialog SUBSCRIBE for `event: presence` or `event: dialog`.
    ///
    /// The implementor is responsible for:
    /// - Checking the Event header matches "presence" or "dialog"
    /// - Extracting the presentity AOR from Request-URI
    /// - Sending 200 OK with Expires header via `handle`
    /// - Adding a watcher subscription
    /// - Sending an initial NOTIFY with current state (PIDF or dialog-info)
    ///
    /// Returns `Ok(())` if handled, `Err` if not a presence/dialog subscription
    /// (allowing fallback to B2BUA in-dialog handling).
    ///
    /// `source` is the address the request arrived from: a digest refused
    /// on this node's own challenge counts toward blocking it
    /// ([`crate::auth_block`]).
    ///
    /// `inbound` is the TCP or TLS connection it came on: the
    /// subscription's NOTIFYs go down it while it is open (#627).
    async fn handle_subscribe(
        &self,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        source: Option<std::net::IpAddr>,
        inbound: Option<crate::flow::Inbound>,
    ) -> Result<()>;

    /// Handle a PUBLISH request for `event: presence` (RFC 3903).
    ///
    /// The implementor is responsible for:
    /// - Parsing the PIDF XML body
    /// - Updating the presentity's state
    /// - Sending 200 OK with SIP-ETag via `handle`
    /// - Triggering NOTIFY to all watchers
    ///
    /// Returns `Ok(())` if handled, `Err` if not a presence PUBLISH.
    ///
    /// `source` as for [`handle_subscribe`](Self::handle_subscribe).
    async fn handle_publish(
        &self,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        source: Option<std::net::IpAddr>,
    ) -> Result<()>;

    /// Notify all watchers of a presentity about a state change.
    ///
    /// Called when presence state changes due to:
    /// - Call start/end (auto phone state)
    /// - Registration/unregistration
    /// - HTTP API update
    /// - PUBLISH from user agent
    ///
    /// Sends NOTIFY with appropriate body (PIDF for `event: presence`,
    /// dialog-info for `event: dialog`) to each watcher's Contact URI.
    async fn notify_watchers(&self, aor: &str, tenant_id: &TenantId) -> Result<()>;

    /// Send terminated NOTIFY to a list of watchers (e.g., on expiry or shutdown).
    ///
    /// The `reason` is placed in the Subscription-State header as
    /// `terminated;reason={reason}` per RFC 3265 §3.2.4.
    async fn send_terminated_notifies(
        &self,
        _watchers: &[fcp_presence::Watcher],
        _reason: &str,
    ) -> Result<()> {
        Ok(())
    }

    /// Whether the member with this extension is in do not disturb or on a
    /// call (`docs/PRESENCE.md` §2).
    ///
    /// Used by hunt group routing to skip busy members when `skip_busy` is enabled.
    fn is_busy(&self, _tenant_id: &TenantId, _extension: &str) -> bool {
        false
    }
}

// ============================================================================
// extract_aor utility
// ============================================================================

/// Extract AOR (user@domain) from a SIP URI string.
///
/// Handles formats: `"sip:alice@example.com"`, `"sip:alice@example.com:5060"`,
/// `"alice@example.com"`, `"<sip:alice@example.com>"`,
/// `"\"Alice\" <sip:alice@example.com>"`.
pub fn extract_aor(uri: &str) -> Option<String> {
    // Strip display name and angle brackets: "Alice" <sip:alice@example.com> → sip:alice@example.com
    let uri = if let Some(start) = uri.find('<') {
        let end = uri.find('>').unwrap_or(uri.len());
        &uri[start + 1..end]
    } else {
        uri
    };

    // Strip sip:/sips: scheme
    let uri = uri
        .strip_prefix("sip:")
        .or_else(|| uri.strip_prefix("sips:"))
        .unwrap_or(uri);

    // Must contain @ to be a valid AOR
    if !uri.contains('@') {
        return None;
    }

    // Take user@host, strip port/parameters
    let aor = uri.split(';').next().unwrap_or(uri);

    // Remove port from host: user@host:5060 → user@host
    if let Some((user_host, _port)) = aor.rsplit_once(':') {
        // Verify this looks like user@host (the ':' was a port separator)
        if user_host.contains('@') {
            return Some(user_host.to_string());
        }
    }

    Some(aor.to_string())
}

// ============================================================================
// SipPresenceHandler — concrete PresenceHandler implementation
// ============================================================================

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context};
use sip_core::SipUri;
use tracing::{debug, info, warn};

use crate::uac::SipUserAgentClient;
use fcp_core::{CredentialStore, TenantId};
use fcp_presence::{PresenceManager, Watcher};

#[derive(Clone)]
struct PresenceDigestAuth {
    authenticator: Arc<crate::auth::Ha1Authenticator<crate::registrar::CredentialStoreAdapter>>,
}

/// SIP presence handler that bridges SIP signaling with PresenceManager.
pub struct SipPresenceHandler {
    /// Presence state manager
    presence: PresenceManager,
    /// UAC for sending NOTIFY requests
    uac: Arc<SipUserAgentClient>,
    /// Where a request belongs when its domain names no tenant (a
    /// single-tenant deployment, or a host literal).
    tenant_id: TenantId,
    /// The tenants, so a request's domain says whose presence it is about.
    tenant_store: Option<Arc<dyn fcp_core::storage::TenantStore>>,
    /// Devices, extensions and lines: devices' own credentials, and whom a
    /// credential may act as (`crate::hoteling::may_act_as`).
    identity: Option<Arc<fcp_core::DynStorage>>,
    /// Whether a digest must be signed for the Request-URI (#307).
    digest_uri_check: bool,
    /// Default subscription expiry in seconds; live (`reconfigure`,
    /// `docs/CONFIGURATION_IN_DATABASE.md` C5), shared with the clones.
    default_expires: Arc<std::sync::atomic::AtomicU32>,
    /// The SUBSCRIBE and PUBLISH limiters, per source address and per
    /// presentity, each at its own rate; made again when a rate changes.
    limiters: Arc<std::sync::RwLock<Limiters>>,
    /// Optional digest authenticator for SUBSCRIBE/PUBLISH identity checks;
    /// live (`set_digest_auth`).
    auth: Arc<std::sync::RwLock<Option<PresenceDigestAuth>>>,
    /// What this node accepts, when it keeps limits: a draining node grants
    /// short subscriptions so its watchers come back somewhere that is
    /// serving (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
    admission: Option<Arc<dyn crate::admission::NodeAdmission>>,
    /// A delivery queue per subscription: a watcher's NOTIFYs go in the
    /// order their events happened, and one that does not answer delays
    /// only its own, never the node's other lamps.
    deliveries: Arc<dashmap::DashMap<String, tokio::sync::mpsc::UnboundedSender<Delivery>>>,
    /// People's presence as the admin announces it (`docs/PRESENCE.md`):
    /// laid on an address before its first watcher is told, and asked by
    /// hunt groups.
    people: Option<Arc<crate::person_presence::PeopleOnPhones>>,
    /// The TCP or TLS connection each subscription's SUBSCRIBE came on,
    /// by subscription id: its NOTIFYs go down it (#627).
    connections: crate::flow::SubscriberConnections,
}

/// The presence handler's rate limiters. A presentity has limits of its
/// own, apart from a source's: before, a presentity was held to the
/// per-address rate, so twenty BLF phones watching one person and
/// rebooting together were refused (`docs/SETTINGS_AUDIT.md` §2.4).
struct Limiters {
    rates: LimiterRates,
    subscribe_per_ip: Arc<sip_ratelimit::RateLimiter>,
    subscribe_per_aor: Arc<sip_ratelimit::RateLimiter>,
    publish_per_ip: Arc<sip_ratelimit::RateLimiter>,
    publish_per_aor: Arc<sip_ratelimit::RateLimiter>,
}

/// The rates a minute the limiters are made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LimiterRates {
    subscribe_per_ip: u32,
    subscribe_per_aor: u32,
    publish_per_ip: u32,
    publish_per_aor: u32,
}

impl LimiterRates {
    fn of(config: &fcp_presence::PresenceConfig) -> Self {
        Self {
            subscribe_per_ip: config.subscribe_rate_limit_per_ip,
            subscribe_per_aor: config.subscribe_rate_limit_per_aor,
            publish_per_ip: config.publish_rate_limit_per_ip,
            publish_per_aor: config.publish_rate_limit_per_aor,
        }
    }
}

impl Limiters {
    /// Whether a SUBSCRIBE from `source` for `presentity` is within both
    /// its source's and its presentity's rate.
    fn subscribe(&self, source: &str, presentity: &str) -> bool {
        self.subscribe_per_ip.check_rate_limit(source)
            && self.subscribe_per_aor.check_rate_limit(presentity)
    }

    /// As [`Self::subscribe`], for a PUBLISH.
    fn publish(&self, source: &str, presentity: &str) -> bool {
        self.publish_per_ip.check_rate_limit(source)
            && self.publish_per_aor.check_rate_limit(presentity)
    }

    fn new(rates: LimiterRates) -> Self {
        Self {
            rates,
            subscribe_per_ip: rate_limiter(rates.subscribe_per_ip, 20),
            subscribe_per_aor: rate_limiter(rates.subscribe_per_aor, 50),
            publish_per_ip: rate_limiter(rates.publish_per_ip, 30),
            publish_per_aor: rate_limiter(rates.publish_per_aor, 60),
        }
    }

    /// The limiters for `rates`, keeping each whose rate is unchanged (and
    /// its counts).
    fn changed_to(&self, rates: LimiterRates) -> Self {
        let keep = |was: u32, now: u32, limiter: &Arc<sip_ratelimit::RateLimiter>, fallback| {
            if was == now {
                Arc::clone(limiter)
            } else {
                rate_limiter(now, fallback)
            }
        };
        let old = self.rates;
        Self {
            rates,
            subscribe_per_ip: keep(
                old.subscribe_per_ip,
                rates.subscribe_per_ip,
                &self.subscribe_per_ip,
                20,
            ),
            subscribe_per_aor: keep(
                old.subscribe_per_aor,
                rates.subscribe_per_aor,
                &self.subscribe_per_aor,
                50,
            ),
            publish_per_ip: keep(
                old.publish_per_ip,
                rates.publish_per_ip,
                &self.publish_per_ip,
                30,
            ),
            publish_per_aor: keep(
                old.publish_per_aor,
                rates.publish_per_aor,
                &self.publish_per_aor,
                60,
            ),
        }
    }
}

/// A per-source limiter of `rate` a minute (`fallback` when `rate` is not
/// one the limiter takes).
fn rate_limiter(rate: u32, fallback: u32) -> Arc<sip_ratelimit::RateLimiter> {
    Arc::new(sip_ratelimit::RateLimiter::new(
        sip_ratelimit::RateLimitConfig::new(rate, 60)
            .unwrap_or_else(|_| sip_ratelimit::RateLimitConfig::new(fallback, 60).unwrap()),
    ))
}

/// One NOTIFY waiting for its watcher's queue.
struct Delivery {
    watcher: Watcher,
    subscription_state: String,
    event: &'static str,
    content_type: &'static str,
    body: String,
}

/// How long terminated NOTIFYs are waited on, together.
const TERMINATED_NOTIFY_WAIT: Duration = Duration::from_secs(5);

/// How long a watcher's queue waits for more before its worker goes.
const DELIVERY_IDLE: Duration = Duration::from_secs(60);

/// Parsed SUBSCRIBE context for easier dispatch.
struct SubscribeContext {
    event: String,
    presentity_aor: String,
    watcher_aor: String,
    contact_uri: String,
    expires: u32,
    /// Whose presence this is: the presentity's tenant.
    tenant_id: TenantId,
    /// The TCP or TLS connection the SUBSCRIBE came on.
    inbound: Option<crate::flow::Inbound>,
}

impl SipPresenceHandler {
    pub fn new(
        presence: PresenceManager,
        uac: Arc<SipUserAgentClient>,
        tenant_id: TenantId,
        default_expires: u32,
    ) -> Self {
        let limiters = Limiters::new(LimiterRates::of(&presence.config()));
        Self {
            presence,
            uac,
            tenant_id,
            tenant_store: None,
            identity: None,
            digest_uri_check: true,
            default_expires: Arc::new(std::sync::atomic::AtomicU32::new(default_expires)),
            limiters: Arc::new(std::sync::RwLock::new(limiters)),
            auth: Arc::new(std::sync::RwLock::new(None)),
            admission: None,
            deliveries: Arc::new(dashmap::DashMap::new()),
            people: None,
            connections: crate::flow::SubscriberConnections::new(),
        }
    }

    /// Put a NOTIFY on its watcher's queue, starting the queue's worker
    /// when it has none. The send happens under the map's entry, so a
    /// worker that retires (removing its entry first) has every NOTIFY
    /// handed to it already in its channel.
    fn enqueue(&self, delivery: Delivery) {
        let key = delivery.watcher.subscription_id.clone();
        let mut entry = self
            .deliveries
            .entry(key.clone())
            .or_insert_with(|| self.start_delivery_worker(key.clone()));
        if let Err(tokio::sync::mpsc::error::SendError(delivery)) = entry.send(delivery) {
            // The worker is gone without having removed itself: replace it.
            let tx = self.start_delivery_worker(key);
            let _ = tx.send(delivery);
            *entry = tx;
        }
    }

    fn start_delivery_worker(&self, key: String) -> tokio::sync::mpsc::UnboundedSender<Delivery> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Delivery>();
        let uac = Arc::clone(&self.uac);
        let presence = self.presence.clone();
        let deliveries = Arc::clone(&self.deliveries);
        let connections = self.connections.clone();
        let ours = tx.clone();
        tokio::spawn(async move {
            loop {
                match tokio::time::timeout(DELIVERY_IDLE, rx.recv()).await {
                    Ok(Some(d)) => deliver(&uac, &presence, &connections, &d).await,
                    Ok(None) => return,
                    Err(_) => {
                        deliveries.remove_if(&key, |_, tx| tx.same_channel(&ours));
                        while let Ok(d) = rx.try_recv() {
                            deliver(&uac, &presence, &connections, &d).await;
                        }
                        return;
                    }
                }
            }
        });
        tx
    }

    /// What this node accepts, so a draining one shortens the
    /// subscriptions it grants (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
    pub fn with_admission(
        mut self,
        admission: Option<Arc<dyn crate::admission::NodeAdmission>>,
    ) -> Self {
        self.admission = admission;
        self
    }

    /// Resolve each request's tenant from its domain (the presentity's), as
    /// the registrar does; call before
    /// [`with_digest_auth`](Self::with_digest_auth), so credentials are
    /// looked up in the right tenant too.
    pub fn with_tenant_store(mut self, store: Arc<dyn fcp_core::storage::TenantStore>) -> Self {
        self.tenant_store = Some(store);
        self
    }

    /// Devices with credentials of their own (an app install, a hot desk)
    /// may subscribe as whom they may act for, as they register and call;
    /// call before [`with_digest_auth`](Self::with_digest_auth).
    pub fn with_identity(mut self, storage: Arc<fcp_core::DynStorage>) -> Self {
        self.identity = Some(storage);
        self
    }

    /// Whether a digest must be signed for the Request-URI (on by
    /// default; `[registrar] digest_uri_check`, #307); call before
    /// [`with_digest_auth`](Self::with_digest_auth).
    pub fn with_digest_uri_check(mut self, check: bool) -> Self {
        self.digest_uri_check = check;
        self
    }

    /// People's presence (`docs/PRESENCE.md` §3): a person's is laid on an
    /// address before its first watcher is told, and hunt groups skip a
    /// member in do not disturb or on a call.
    pub fn with_people(mut self, people: Arc<crate::person_presence::PeopleOnPhones>) -> Self {
        self.people = Some(people);
        self
    }

    /// The tenant an address belongs to: the one claiming its domain, the
    /// default for a host literal or without tenants. `None` for a domain
    /// no tenant claims.
    async fn tenant_of(&self, aor: &str) -> Option<TenantId> {
        // Presence keeps addresses without a scheme; the resolver reads one.
        let uri = if aor.starts_with("sip:") || aor.starts_with("sips:") {
            aor.to_string()
        } else {
            format!("sip:{aor}")
        };
        crate::registrar::resolve_tenant_for_inputs(
            self.tenant_store.as_ref(),
            None,
            Some(self.tenant_id),
            Some(&uri),
            None,
        )
        .await
        .ok()
    }

    pub fn with_digest_auth(
        self,
        credential_store: Arc<dyn CredentialStore>,
        realm: String,
    ) -> Self {
        let uri_check = self.digest_uri_check;
        self.set_digest_auth(Some(credential_store), realm, uri_check);
        self
    }

    /// Check SUBSCRIBE and PUBLISH against `credential_store` in `realm`, or
    /// nobody's with `None`, from now on (`docs/CONFIGURATION_IN_DATABASE.md`
    /// C5: the registrar's realm, `auth_enabled` and `digest_uri_check`).
    pub fn set_digest_auth(
        &self,
        credential_store: Option<Arc<dyn CredentialStore>>,
        realm: String,
        uri_check: bool,
    ) {
        let auth = credential_store.map(|store| {
            let adapter = crate::registrar::CredentialStoreAdapter::new(store, realm.clone())
                .with_tenant_context(self.tenant_store.clone(), Some(self.tenant_id))
                .with_identity(self.identity.clone());
            PresenceDigestAuth {
                authenticator: Arc::new(
                    crate::auth::Ha1Authenticator::new(realm, adapter).with_uri_check(uri_check),
                ),
            }
        });
        *self.auth.write().unwrap_or_else(|e| e.into_inner()) = auth;
    }

    /// Change the default subscription expiry, and take the SUBSCRIBE and
    /// PUBLISH rates (per source and per presentity) from the presence
    /// manager's configuration as it now is, for the requests that follow.
    /// A limiter whose rate changed starts its counts again.
    pub fn reconfigure(&self, default_expires: u32) {
        self.default_expires
            .store(default_expires, std::sync::atomic::Ordering::Relaxed);
        let rates = LimiterRates::of(&self.presence.config());
        let mut limiters = self.limiters.write().unwrap_or_else(|e| e.into_inner());
        if limiters.rates != rates {
            *limiters = limiters.changed_to(rates);
        }
    }

    fn auth(&self) -> Option<PresenceDigestAuth> {
        self.auth.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Whether a SUBSCRIBE from `source` for `presentity` is within both
    /// its source's and its presentity's rate.
    fn subscribe_allowed(&self, source: &str, presentity: &str) -> bool {
        self.limiters
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .subscribe(source, presentity)
    }

    /// As [`Self::subscribe_allowed`], for a PUBLISH.
    fn publish_allowed(&self, source: &str, presentity: &str) -> bool {
        self.limiters
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .publish(source, presentity)
    }

    fn clone_for_async(&self) -> Self {
        Self {
            presence: self.presence.clone(),
            uac: Arc::clone(&self.uac),
            tenant_id: self.tenant_id,
            tenant_store: self.tenant_store.clone(),
            identity: self.identity.clone(),
            digest_uri_check: self.digest_uri_check,
            default_expires: Arc::clone(&self.default_expires),
            limiters: Arc::clone(&self.limiters),
            auth: Arc::clone(&self.auth),
            admission: self.admission.clone(),
            deliveries: Arc::clone(&self.deliveries),
            people: self.people.clone(),
            connections: self.connections.clone(),
        }
    }

    /// Extract the presentity AOR from a SIP Request-URI.
    fn extract_presentity_aor(request: &sip_core::Request) -> Option<String> {
        // Request-URI is like sip:alice@example.com
        let uri_str = request.uri().to_string();
        let uri = uri_str
            .strip_prefix("sip:")
            .or_else(|| uri_str.strip_prefix("sips:"))
            .unwrap_or(&uri_str);

        if uri.contains('@') {
            // Strip port/params: alice@example.com:5060;transport=tcp → alice@example.com
            let aor = uri.split(';').next().unwrap_or(uri);
            if let Some((user_host, _port)) = aor.rsplit_once(':') {
                if user_host.contains('@') {
                    return Some(user_host.to_string());
                }
            }
            Some(aor.to_string())
        } else {
            None
        }
    }

    /// Extract the watcher AOR from the From header.
    fn extract_watcher_aor(request: &sip_core::Request) -> Option<String> {
        let from = request.headers().get("From")?;
        extract_aor(from)
    }

    /// Extract the Contact URI from the request (where to send NOTIFY).
    fn extract_contact_uri(request: &sip_core::Request) -> Option<String> {
        let contact = request.headers().get("Contact")?;
        let contact_str: &str = contact;

        // Extract URI from < > brackets if present
        if let Some(start) = contact_str.find('<') {
            let end = contact_str.find('>').unwrap_or(contact_str.len());
            Some(contact_str[start + 1..end].to_string())
        } else {
            // Bare URI
            Some(contact_str.trim().to_string())
        }
    }

    /// Extract the Event header value.
    fn extract_event(request: &sip_core::Request) -> Option<String> {
        let event = sip_parse::header(request.headers(), "Event")?;
        // Event header may have parameters: "presence;id=xxx" — take just the package
        Some(
            event
                .split(';')
                .next()
                .unwrap_or(event)
                .trim()
                .to_lowercase(),
        )
    }

    /// Extract the Expires header value.
    fn extract_expires(request: &sip_core::Request) -> Option<u32> {
        sip_parse::header(request.headers(), "Expires").and_then(|v| v.parse::<u32>().ok())
    }

    /// Extract SIP-If-Match header value.
    fn extract_sip_if_match(request: &sip_core::Request) -> Option<String> {
        sip_parse::header(request.headers(), "SIP-If-Match").map(|v| v.trim().to_string())
    }

    fn extract_authorization_username(request: &sip_core::Request) -> Option<String> {
        let header = request
            .headers()
            .get_smol("Authorization")
            .or_else(|| request.headers().get_smol("Proxy-Authorization"))?;
        let auth = sip_parse::parse_authorization_header(header)?;
        Some(
            auth.param("username")?
                .as_str()
                .trim_end_matches('@')
                .to_string(),
        )
    }

    fn extract_aor_username(aor: &str) -> Option<&str> {
        aor.split('@').next().filter(|user| !user.is_empty())
    }

    async fn authenticate_request_identity(
        &self,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        expected_aor: &str,
        source: Option<std::net::IpAddr>,
    ) -> Result<bool> {
        let Some(auth) = self.auth() else {
            return Ok(true);
        };

        let challenge = || auth.authenticator.challenge(request);

        let Some(username) = Self::extract_authorization_username(request) else {
            auth.authenticator.note_challenged(request, source);
            handle.send_final(challenge()?).await;
            return Ok(false);
        };

        match auth.authenticator.authenticate_at(request, source).await {
            crate::auth::AuthOutcome::Authenticated { .. } => {}
            // A nonce this node did not issue, or one already spent, is
            // not proof; the client is told to retry against a fresh one.
            crate::auth::AuthOutcome::Stale => {
                handle
                    .send_final(auth.authenticator.challenge_stale(request)?)
                    .await;
                return Ok(false);
            }
            crate::auth::AuthOutcome::Failed => {
                handle.send_final(challenge()?).await;
                return Ok(false);
            }
            // Signed for another Request-URI (#307): a retry would be too.
            crate::auth::AuthOutcome::WrongUri { .. } => {
                let response =
                    sip_uas::UserAgentServer::create_response(request, 400, "Bad Request");
                handle.send_final(response).await;
                return Ok(false);
            }
        }

        let expected_username = Self::extract_aor_username(expected_aor)
            .ok_or_else(|| anyhow::anyhow!("Invalid AOR '{}'", expected_aor))?;
        // The credentials' own name, or one they may act as: a device for
        // its owner, a user for their extension or line.
        let may_act = username == expected_username
            || match (&self.identity, self.tenant_of(expected_aor).await) {
                (Some(identity), Some(tenant)) => {
                    crate::hoteling::may_act_as(identity, &tenant, &username, expected_username)
                        .await
                }
                _ => false,
            };
        if !may_act {
            let response = sip_uas::UserAgentServer::create_response(request, 403, "Forbidden");
            handle.send_final(response).await;
            return Ok(false);
        }

        Ok(true)
    }

    /// Send 200 OK for PUBLISH with SIP-ETag and Expires.
    async fn send_publish_ok(
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        etag: &str,
        expires: u32,
    ) {
        let mut response = sip_uas::UserAgentServer::create_response(request, 200, "OK");
        let _ = response.headers_mut().push(
            smol_str::SmolStr::new("SIP-ETag"),
            smol_str::SmolStr::new(etag),
        );
        let _ = response.headers_mut().push(
            smol_str::SmolStr::new("Expires"),
            smol_str::SmolStr::new(expires.to_string()),
        );
        handle.send_final(response).await;
    }

    /// Spawn a background task to notify watchers of a state change.
    fn spawn_notify_watchers(&self, aor: &str, tenant_id: TenantId) {
        let delay = self.presence.notify_delay();
        let handler = self.clone_for_async();
        let aor = aor.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Err(e) = handler.notify_watchers(&aor, &tenant_id).await {
                warn!(error = %e, aor = %aor, "Failed to notify watchers after PUBLISH");
            }
        });
    }

    /// Extract source IP from the top Via header's received param or sent-by host.
    fn extract_source_ip(request: &sip_core::Request) -> String {
        if let Some(via) = sip_parse::header(request.headers(), "Via") {
            // Try to extract "received" parameter first
            if let Some(pos) = via.find("received=") {
                let rest = &via[pos + 9..];
                let end = rest
                    .find(|c: char| c == ';' || c == ',' || c.is_whitespace())
                    .unwrap_or(rest.len());
                return rest[..end].to_string();
            }
            // Fall back to sent-by host (between protocol and ;params)
            // Via: SIP/2.0/UDP 192.168.1.100:5060;branch=...
            if let Some(host_start) = via.rfind(' ') {
                let host_part = &via[host_start + 1..];
                let end = host_part.find([';', ',']).unwrap_or(host_part.len());
                let host_port = &host_part[..end];
                // Strip port
                if let Some((host, _)) = host_port.rsplit_once(':') {
                    return host.to_string();
                }
                return host_port.to_string();
            }
        }
        "unknown".to_string()
    }

    /// Process pending NOTIFY retries from the retry queue.
    pub async fn process_retry_queue(&self) {
        let due_entries = self.presence.dequeue_due_retries();
        if due_entries.is_empty() {
            return;
        }

        let (base_delay_ms, max_delay_ms, max_retries) = self.presence.retry_config();

        for entry in due_entries {
            match self
                .send_notify_to_watcher(&entry.watcher, &entry.subscription_state)
                .await
            {
                Ok(()) => {
                    // Success — remove from retry queue
                    self.presence.remove_retry(
                        &entry.watcher.subscription_id,
                        &entry.watcher.presentity_aor,
                    );
                    debug!(
                        watcher = %entry.watcher.watcher_aor,
                        presentity = %entry.watcher.presentity_aor,
                        attempt = entry.attempt,
                        "NOTIFY retry succeeded"
                    );
                }
                Err(_) => {
                    let next_attempt = entry.attempt + 1;
                    if next_attempt > max_retries {
                        warn!(
                            watcher = %entry.watcher.watcher_aor,
                            presentity = %entry.watcher.presentity_aor,
                            attempts = next_attempt,
                            "NOTIFY retry max attempts exceeded, giving up"
                        );
                        // Send giveup NOTIFY before removing
                        let _ = self
                            .send_notify_to_watcher(&entry.watcher, "terminated;reason=giveup")
                            .await;
                        self.presence.remove_retry(
                            &entry.watcher.subscription_id,
                            &entry.watcher.presentity_aor,
                        );
                    } else {
                        // Re-enqueue with exponential backoff
                        let delay_ms =
                            (base_delay_ms * 2u64.pow(next_attempt - 1)).min(max_delay_ms);
                        let retry = fcp_presence::NotifyRetryEntry {
                            watcher: entry.watcher,
                            subscription_state: entry.subscription_state,
                            attempt: next_attempt,
                            next_retry_at: Instant::now() + Duration::from_millis(delay_ms),
                            created_at: entry.created_at,
                        };
                        self.presence.enqueue_retry(retry);
                    }
                }
            }
        }
    }

    /// Force-terminate a specific watcher subscription with `terminated;reason=forced`.
    /// Used by admin APIs to forcibly remove a subscription.
    pub async fn terminate_watcher_forced(
        &self,
        presentity_aor: &str,
        subscription_id: &str,
        tenant_id: &TenantId,
    ) -> Result<()> {
        if let Some(watcher) = self.presence.force_terminate_watcher_for_tenant(
            presentity_aor,
            subscription_id,
            tenant_id,
        ) {
            let _ = self
                .send_notify_to_watcher(&watcher, "terminated;reason=forced")
                .await;
            self.presence
                .remove_watcher_for_tenant(presentity_aor, subscription_id, tenant_id)
                .await;
            info!(
                presentity = %presentity_aor,
                watcher = %watcher.watcher_aor,
                "Watcher force-terminated"
            );
        }
        Ok(())
    }

    /// Remove a presentity and send `terminated;reason=noresource` to all its watchers.
    /// Used by admin APIs when deleting a presentity.
    pub async fn terminate_watchers_noresource(
        &self,
        aor: &str,
        tenant_id: &TenantId,
    ) -> Result<()> {
        let watchers = self
            .presence
            .remove_presence_with_watchers(aor, tenant_id)
            .await;

        let sub_state = "terminated;reason=noresource";
        for watcher in &watchers {
            if let Err(e) = self.send_notify_to_watcher(watcher, sub_state).await {
                warn!(
                    watcher = %watcher.watcher_aor,
                    error = %e,
                    "Failed to send noresource NOTIFY"
                );
            }
        }

        info!(
            aor = %aor,
            watcher_count = watchers.len(),
            "Presentity removed with noresource NOTIFYs"
        );
        Ok(())
    }

    /// The expiry this node grants for what the watcher asked for.
    ///
    /// Zero is an unsubscribe and is never lifted into the configured
    /// range: a watcher leaving must not be handed a subscription, the way
    /// a device deregistering must not be handed a registration
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). A draining node grants no
    /// more than its drain cap, so the watcher comes back within the minute
    /// and is placed on a node that is serving.
    fn clamp_subscribe_expires(&self, requested: u32) -> u32 {
        granted_subscribe_expiry(
            requested,
            self.presence.cap_subscription_expiry(requested),
            self.admission.as_ref().and_then(|a| a.drain_expiry_cap()),
        )
    }

    /// Compute Subscription-State "active;expires=N" for a watcher.
    fn subscription_state_active(watcher: &Watcher) -> String {
        let remaining = watcher
            .expires_at
            .saturating_duration_since(Instant::now())
            .as_secs();
        format!("active;expires={remaining}")
    }

    /// Send NOTIFY to a single watcher with the appropriate body and Subscription-State.
    async fn send_notify_to_watcher(
        &self,
        watcher: &Watcher,
        subscription_state: &str,
    ) -> Result<()> {
        let (event, content_type, body) = match watcher.event_package.as_str() {
            "dialog" => {
                let xml = self
                    .presence
                    .generate_dialog_info_for_tenant(&watcher.presentity_aor, &watcher.tenant_id);
                ("dialog", "application/dialog-info+xml", xml)
            }
            "presence.winfo" => {
                let xml = self
                    .presence
                    .generate_watcherinfo_for_tenant(&watcher.presentity_aor, &watcher.tenant_id)
                    .unwrap_or_else(|e| {
                        warn!(error = %e, "Failed to generate watcherinfo XML");
                        "<watcherinfo xmlns=\"urn:ietf:params:xml:ns:watcherinfo\" version=\"0\" state=\"full\"></watcherinfo>".to_string()
                    });
                ("presence.winfo", "application/watcherinfo+xml", xml)
            }
            _ => {
                let xml = self
                    .presence
                    .generate_pidf_for_tenant(&watcher.presentity_aor, &watcher.tenant_id)
                    .unwrap_or_else(|| {
                        fcp_presence::pidf::generate_pidf(
                            &watcher.presentity_aor,
                            &fcp_presence::PresenceState::Closed,
                            None,
                            None,
                        )
                    });
                ("presence", "application/pidf+xml", xml)
            }
        };

        self.send_notify_with_body(watcher, subscription_state, event, content_type, &body)
            .await
    }

    /// Send NOTIFY to a single watcher with a pre-built body, now.
    async fn send_notify_with_body(
        &self,
        watcher: &Watcher,
        subscription_state: &str,
        event: &str,
        content_type: &str,
        body: &str,
    ) -> Result<()> {
        send_notify(
            &self.uac,
            &self.presence,
            &self.connections,
            watcher,
            subscription_state,
            event,
            content_type,
            body,
        )
        .await
    }

    /// Parse SUBSCRIBE request into a context struct.
    fn parse_subscribe_context(&self, request: &sip_core::Request) -> Result<SubscribeContext> {
        let event =
            Self::extract_event(request).ok_or_else(|| anyhow::anyhow!("Missing Event header"))?;

        if event != "presence" && event != "dialog" && event != "presence.winfo" {
            bail!("Not a presence/dialog/winfo subscription (event: {event})");
        }

        let presentity_aor = Self::extract_presentity_aor(request)
            .ok_or_else(|| anyhow::anyhow!("Cannot extract presentity AOR from Request-URI"))?;

        let watcher_aor = Self::extract_watcher_aor(request)
            .ok_or_else(|| anyhow::anyhow!("Missing or invalid From header in SUBSCRIBE"))?;

        let contact_uri = Self::extract_contact_uri(request)
            .ok_or_else(|| anyhow::anyhow!("Missing Contact header in SUBSCRIBE"))?;

        let raw_expires = Self::extract_expires(request).unwrap_or(
            self.default_expires
                .load(std::sync::atomic::Ordering::Relaxed),
        );
        let expires = self.clamp_subscribe_expires(raw_expires);

        Ok(SubscribeContext {
            event,
            presentity_aor,
            watcher_aor,
            contact_uri,
            expires,
            tenant_id: self.tenant_id,
            inbound: None,
        })
    }

    /// Check authorization for SUBSCRIBE. Sends 403 and returns false if denied.
    async fn check_subscribe_auth(
        &self,
        ctx: &SubscribeContext,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        source: Option<std::net::IpAddr>,
    ) -> Result<bool> {
        if !self
            .authenticate_request_identity(request, handle, &ctx.watcher_aor, source)
            .await?
        {
            return Ok(false);
        }

        // A presentity's own policy decides when there is one. Without one,
        // a colleague may watch: a watcher in the presentity's tenant (busy
        // lamps on a PBX need no setup); anyone else only themselves.
        let authorized = if self
            .presence
            .get_auth_policy_for_tenant(&ctx.presentity_aor, &ctx.tenant_id)
            .is_some()
        {
            self.presence.is_watcher_authorized_for_tenant(
                &ctx.watcher_aor,
                &ctx.presentity_aor,
                &ctx.tenant_id,
                &ctx.event,
            )
        } else {
            ctx.watcher_aor.eq_ignore_ascii_case(&ctx.presentity_aor)
                || self.tenant_of(&ctx.watcher_aor).await == Some(ctx.tenant_id)
        };
        if !authorized {
            info!(
                watcher = %ctx.watcher_aor,
                presentity = %ctx.presentity_aor,
                "SUBSCRIBE rejected by auth policy"
            );
            let response = sip_uas::UserAgentServer::create_response(request, 403, "Forbidden");
            handle.send_final(response).await;
            return Ok(false);
        }
        Ok(true)
    }

    /// Handle unsubscribe (Expires: 0).
    async fn handle_unsubscribe(
        &self,
        ctx: &SubscribeContext,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
    ) -> Result<()> {
        let watchers = self
            .presence
            .get_watchers_for_tenant(&ctx.presentity_aor, &ctx.tenant_id);
        // The subscription this dialog holds, not another device's.
        let call_id = sip_parse::header(request.headers(), "Call-ID")
            .map(|c| c.to_string())
            .unwrap_or_default();
        for w in &watchers {
            if w.watcher_aor == ctx.watcher_aor
                && w.event_package == ctx.event
                && w.sip_call_id.as_deref().is_none_or(|c| c == call_id)
            {
                if let Err(e) = self
                    .send_notify_to_watcher(w, "terminated;reason=deactivated")
                    .await
                {
                    warn!(error = %e, "Failed to send terminated NOTIFY on unsubscribe");
                }
                self.presence
                    .remove_watcher(&ctx.presentity_aor, &w.subscription_id)
                    .await;
                break;
            }
        }

        let mut response = sip_uas::UserAgentServer::create_response(request, 200, "OK");
        let _ = response.headers_mut().push(
            smol_str::SmolStr::new("Expires"),
            smol_str::SmolStr::new("0"),
        );
        handle.send_final(response).await;
        Ok(())
    }

    /// Handle SUBSCRIBE refresh for existing subscription.
    async fn handle_subscribe_refresh(
        &self,
        ctx: &SubscribeContext,
        sub_id: &str,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
    ) -> Result<()> {
        let new_expires = Instant::now() + Duration::from_secs(ctx.expires as u64);
        if let Err(e) = self.presence.refresh_watcher_for_tenant(
            &ctx.presentity_aor,
            &ctx.tenant_id,
            sub_id,
            new_expires,
        ) {
            warn!(error = %e, "Failed to refresh existing watcher");
        }
        self.connections.arrived(sub_id, ctx.inbound.clone());

        let mut response = sip_uas::UserAgentServer::create_response(request, 200, "OK");
        let _ = response.headers_mut().push(
            smol_str::SmolStr::new("Expires"),
            smol_str::SmolStr::new(ctx.expires.to_string()),
        );
        handle.send_final(response).await;

        // Send NOTIFY with active state for refreshed subscription
        let refreshed_watchers = self
            .presence
            .get_watchers_for_tenant(&ctx.presentity_aor, &ctx.tenant_id);
        if let Some(w) = refreshed_watchers
            .iter()
            .find(|w| w.subscription_id == sub_id)
        {
            let sub_state = Self::subscription_state_active(w);
            let delay = self.presence.notify_delay();
            let handler = self.clone_for_async();
            let watcher_clone = w.clone();
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                if let Err(e) = handler
                    .send_notify_to_watcher(&watcher_clone, &sub_state)
                    .await
                {
                    warn!(error = %e, "Failed to send NOTIFY for refreshed subscription");
                }
            });
        }

        Ok(())
    }

    /// Handle watcher-info SUBSCRIBE (RFC 3857/3858).
    async fn handle_winfo_subscribe(
        &self,
        ctx: &SubscribeContext,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
    ) -> Result<()> {
        let subscription_id = uuid::Uuid::new_v4().to_string();

        if ctx.expires == 0 {
            // Unsubscribe from winfo
            let winfo_watchers = self
                .presence
                .get_winfo_watchers_for_tenant(&ctx.presentity_aor, &ctx.tenant_id);
            for w in &winfo_watchers {
                if w.watcher_aor == ctx.watcher_aor {
                    self.presence.remove_winfo_watcher_for_tenant(
                        &ctx.presentity_aor,
                        &ctx.tenant_id,
                        &w.subscription_id,
                    );
                    break;
                }
            }
            let mut response = sip_uas::UserAgentServer::create_response(request, 200, "OK");
            let _ = response.headers_mut().push(
                smol_str::SmolStr::new("Expires"),
                smol_str::SmolStr::new("0"),
            );
            handle.send_final(response).await;
            return Ok(());
        }

        let watcher = Watcher {
            watcher_aor: ctx.watcher_aor.clone(),
            presentity_aor: ctx.presentity_aor.clone(),
            subscription_id: subscription_id.clone(),
            expires_at: Instant::now() + Duration::from_secs(ctx.expires as u64),
            tenant_id: ctx.tenant_id,
            contact_uri: ctx.contact_uri.clone(),
            event_package: "presence.winfo".to_string(),
            sip_call_id: None,
            sip_from_tag: None,
            sip_to_tag: None,
        };

        self.presence.add_winfo_watcher(watcher.clone());
        self.connections
            .arrived(&watcher.subscription_id, ctx.inbound.clone());

        let mut response = sip_uas::UserAgentServer::create_response(request, 200, "OK");
        let _ = response.headers_mut().push(
            smol_str::SmolStr::new("Expires"),
            smol_str::SmolStr::new(ctx.expires.to_string()),
        );
        handle.send_final(response).await;

        // Send initial NOTIFY with watcherinfo XML
        let sub_state = Self::subscription_state_active(&watcher);
        let delay = self.presence.notify_delay();
        let handler = self.clone_for_async();

        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Err(e) = handler.send_notify_to_watcher(&watcher, &sub_state).await {
                warn!(error = %e, "Failed to send initial winfo NOTIFY");
            }
        });

        Ok(())
    }

    /// Handle new SUBSCRIBE (create watcher, send initial NOTIFY).
    async fn handle_new_subscription(
        &self,
        ctx: &SubscribeContext,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
    ) -> Result<()> {
        let subscription_id = uuid::Uuid::new_v4().to_string();

        // Extract SIP dialog context from SUBSCRIBE for in-dialog NOTIFYs
        let sip_call_id =
            sip_parse::header(request.headers(), "Call-ID").map(|v| v.trim().to_string());
        let sip_from_tag = sip_parse::header(request.headers(), "From").and_then(|from| {
            from.rsplit_once("tag=")
                .map(|(_, tag)| tag.split(';').next().unwrap_or(tag).trim().to_string())
        });
        // Generate a To-tag for our 200 OK response
        let sip_to_tag = Some(uuid::Uuid::new_v4().simple().to_string());

        let watcher = Watcher {
            watcher_aor: ctx.watcher_aor.clone(),
            presentity_aor: ctx.presentity_aor.clone(),
            subscription_id: subscription_id.clone(),
            expires_at: Instant::now() + Duration::from_secs(ctx.expires as u64),
            tenant_id: ctx.tenant_id,
            contact_uri: ctx.contact_uri.clone(),
            event_package: ctx.event.clone(),
            sip_call_id,
            sip_from_tag,
            sip_to_tag,
        };

        // The person's presence on the address before anyone watches it,
        // so laying it there tells nobody twice.
        if watcher.event_package == "presence" {
            if let Some(people) = &self.people {
                people
                    .seed(&watcher.presentity_aor, &watcher.tenant_id)
                    .await;
            }
        }

        if let Err(e) = self.presence.add_watcher(watcher.clone()).await {
            // A node at its most subscriptions asks the watcher to come back
            // (RFC 6665 §4.2.1), where another error is the node's.
            let response = if e
                .downcast_ref::<fcp_presence::SubscriptionsFull>()
                .is_some()
            {
                info!(error = %e, presentity = %ctx.presentity_aor, "SUBSCRIBE refused");
                let mut response =
                    sip_uas::UserAgentServer::create_response(request, 503, "Service Unavailable");
                let _ = response.headers_mut().push(
                    smol_str::SmolStr::new("Retry-After"),
                    smol_str::SmolStr::new("60"),
                );
                response
            } else {
                warn!(error = %e, "Failed to add presence watcher");
                sip_uas::UserAgentServer::create_response(request, 500, "Server Error")
            };
            handle.send_final(response).await;
            return Ok(());
        }

        self.connections
            .arrived(&watcher.subscription_id, ctx.inbound.clone());

        let mut response = sip_uas::UserAgentServer::create_response(request, 200, "OK");
        let _ = response.headers_mut().push(
            smol_str::SmolStr::new("Expires"),
            smol_str::SmolStr::new(ctx.expires.to_string()),
        );
        handle.send_final(response).await;

        // Send initial NOTIFY with current state and active Subscription-State
        let sub_state = Self::subscription_state_active(&watcher);
        let delay = self.presence.notify_delay();
        let handler = self.clone_for_async();

        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Err(e) = handler.send_notify_to_watcher(&watcher, &sub_state).await {
                warn!(error = %e, "Failed to send initial presence NOTIFY");
            }
        });

        Ok(())
    }
}

/// Send one NOTIFY to a watcher and wait for its answer: a refusal is
/// retried later, a timeout ends the subscription.
async fn send_notify(
    uac: &Arc<SipUserAgentClient>,
    presence: &PresenceManager,
    connections: &crate::flow::SubscriberConnections,
    watcher: &Watcher,
    subscription_state: &str,
    event: &str,
    content_type: &str,
    body: &str,
) -> Result<()> {
    let target_uri =
        SipUri::parse(&watcher.contact_uri).context("Failed to parse watcher contact URI")?;

    let (base_delay_ms, _, _) = presence.retry_config();

    // Down the connection the SUBSCRIBE came on, while it is open.
    let via = connections.get(&watcher.subscription_id);
    if subscription_state.starts_with("terminated") {
        connections.ended(&watcher.subscription_id);
    }
    match uac
        .send_unsolicited_notify_with_state_on(
            &target_uri,
            event,
            content_type,
            body,
            subscription_state,
            via.as_ref(),
        )
        .await
    {
        Ok(response) => {
            if response.code() >= 200 && response.code() < 300 {
                debug!(
                    watcher = %watcher.watcher_aor,
                    presentity = %watcher.presentity_aor,
                    event = %watcher.event_package,
                    sub_state = %subscription_state,
                    "Presence NOTIFY accepted"
                );
                presence
                    .metrics()
                    .inc_counter("fcp_presence_notify_success_total", &[]);
                presence.remove_retry(&watcher.subscription_id, &watcher.presentity_aor);
            } else {
                warn!(
                    watcher = %watcher.watcher_aor,
                    presentity = %watcher.presentity_aor,
                    code = response.code(),
                    "Presence NOTIFY rejected"
                );
                presence
                    .metrics()
                    .inc_counter("fcp_presence_notify_failure_total", &[]);
                let retry = fcp_presence::NotifyRetryEntry {
                    watcher: watcher.clone(),
                    subscription_state: subscription_state.to_string(),
                    attempt: 1,
                    next_retry_at: Instant::now() + Duration::from_millis(base_delay_ms),
                    created_at: Instant::now(),
                };
                presence.enqueue_retry(retry);
            }
        }
        Err(e) if e.to_string().contains("Timer F") => {
            // Nobody there (RFC 6665 §4.2.2): the subscription ends,
            // rather than every later change waiting on it again.
            warn!(
                watcher = %watcher.watcher_aor,
                presentity = %watcher.presentity_aor,
                "Presence NOTIFY timed out; the subscription is removed"
            );
            presence
                .metrics()
                .inc_counter("fcp_presence_notify_failure_total", &[]);
            presence
                .remove_watcher_for_tenant(
                    &watcher.presentity_aor,
                    &watcher.subscription_id,
                    &watcher.tenant_id,
                )
                .await;
        }
        Err(e) => {
            warn!(
                watcher = %watcher.watcher_aor,
                presentity = %watcher.presentity_aor,
                error = %e,
                "Failed to send presence NOTIFY"
            );
            presence
                .metrics()
                .inc_counter("fcp_presence_notify_failure_total", &[]);
            let retry = fcp_presence::NotifyRetryEntry {
                watcher: watcher.clone(),
                subscription_state: subscription_state.to_string(),
                attempt: 1,
                next_retry_at: Instant::now() + Duration::from_millis(base_delay_ms),
                created_at: Instant::now(),
            };
            presence.enqueue_retry(retry);
        }
    }

    Ok(())
}

/// A queued NOTIFY delivered; a failure is the watcher's alone.
async fn deliver(
    uac: &Arc<SipUserAgentClient>,
    presence: &PresenceManager,
    connections: &crate::flow::SubscriberConnections,
    d: &Delivery,
) {
    if let Err(e) = send_notify(
        uac,
        presence,
        connections,
        &d.watcher,
        &d.subscription_state,
        d.event,
        d.content_type,
        &d.body,
    )
    .await
    {
        warn!(watcher = %d.watcher.watcher_aor, error = %e, "Failed to notify watcher");
    }
}

#[async_trait::async_trait]
impl PresenceHandler for SipPresenceHandler {
    fn is_enabled(&self) -> bool {
        self.presence.is_enabled()
    }

    async fn handle_subscribe(
        &self,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        source: Option<std::net::IpAddr>,
        inbound: Option<crate::flow::Inbound>,
    ) -> Result<()> {
        let mut ctx = self.parse_subscribe_context(request)?;
        ctx.inbound = inbound;
        ctx.tenant_id = match self.tenant_of(&ctx.presentity_aor).await {
            Some(tenant) => tenant,
            None => {
                let response = sip_uas::UserAgentServer::create_response(request, 404, "Not Found");
                handle.send_final(response).await;
                return Ok(());
            }
        };

        // Rate limiting: check both per-IP and per-AOR
        let source_ip = Self::extract_source_ip(request);
        if !self.subscribe_allowed(&source_ip, &ctx.presentity_aor) {
            warn!(
                source = %source_ip,
                presentity = %ctx.presentity_aor,
                "SUBSCRIBE rate limited"
            );
            self.presence
                .metrics()
                .inc_counter("fcp_presence_rate_limited_total", &[("type", "subscribe")]);
            let mut response =
                sip_uas::UserAgentServer::create_response(request, 503, "Service Unavailable");
            let _ = response.headers_mut().push(
                smol_str::SmolStr::new("Retry-After"),
                smol_str::SmolStr::new("60"),
            );
            handle.send_final(response).await;
            return Ok(());
        }

        info!(
            presentity = %ctx.presentity_aor,
            watcher = %ctx.watcher_aor,
            event = %ctx.event,
            expires = ctx.expires,
            "Handling presence SUBSCRIBE"
        );

        if !self
            .check_subscribe_auth(&ctx, request, handle, source)
            .await?
        {
            return Ok(());
        }

        // Watcher-info event package (RFC 3857/3858)
        if ctx.event == "presence.winfo" {
            if !self.presence.is_winfo_enabled() {
                let response = sip_uas::UserAgentServer::create_response(request, 489, "Bad Event");
                handle.send_final(response).await;
                return Ok(());
            }
            return self.handle_winfo_subscribe(&ctx, request, handle).await;
        }

        if ctx.expires == 0 {
            return self.handle_unsubscribe(&ctx, request, handle).await;
        }

        // A refresh comes inside its subscription's dialog; another of the
        // watcher's devices is a subscription of its own.
        let call_id = sip_parse::header(request.headers(), "Call-ID")
            .map(|c| c.to_string())
            .unwrap_or_default();
        if let Some(existing_sub_id) = self.presence.find_watcher_in_dialog_for_tenant(
            &ctx.watcher_aor,
            &ctx.presentity_aor,
            &ctx.tenant_id,
            &ctx.event,
            &call_id,
        ) {
            return self
                .handle_subscribe_refresh(&ctx, &existing_sub_id, request, handle)
                .await;
        }

        self.handle_new_subscription(&ctx, request, handle).await
    }

    async fn handle_publish(
        &self,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        source: Option<std::net::IpAddr>,
    ) -> Result<()> {
        // Check Event header — only handle "presence"
        let event =
            Self::extract_event(request).ok_or_else(|| anyhow::anyhow!("Missing Event header"))?;

        if event != "presence" {
            bail!("Not a presence PUBLISH (event: {event})");
        }

        // Rate limiting: check both per-IP and per-AOR
        let source_ip = Self::extract_source_ip(request);
        let presentity_aor = Self::extract_presentity_aor(request).unwrap_or_default();
        if !self.publish_allowed(&source_ip, &presentity_aor) {
            warn!(
                source = %source_ip,
                presentity = %presentity_aor,
                "PUBLISH rate limited"
            );
            self.presence
                .metrics()
                .inc_counter("fcp_presence_rate_limited_total", &[("type", "publish")]);
            let mut response =
                sip_uas::UserAgentServer::create_response(request, 503, "Service Unavailable");
            let _ = response.headers_mut().push(
                smol_str::SmolStr::new("Retry-After"),
                smol_str::SmolStr::new("60"),
            );
            handle.send_final(response).await;
            return Ok(());
        }

        let Some(tenant) = self.tenant_of(&presentity_aor).await else {
            let response = sip_uas::UserAgentServer::create_response(request, 404, "Not Found");
            handle.send_final(response).await;
            return Ok(());
        };
        let if_match = Self::extract_sip_if_match(request);
        let expires = Self::extract_expires(request).unwrap_or(3600);
        let expires = self.presence.cap_publish_expiry(expires);
        let body =
            std::str::from_utf8(request.body()).context("PUBLISH body is not valid UTF-8")?;
        let has_body = !body.is_empty();

        if !self
            .authenticate_request_identity(request, handle, &presentity_aor, source)
            .await?
        {
            return Ok(());
        }

        match (has_body, &if_match) {
            // Initial PUBLISH: body present, no SIP-If-Match
            (true, None) => {
                let update = self
                    .presence
                    .parse_pidf(body)
                    .context("Failed to parse PIDF XML from PUBLISH body")?;

                if update.aor != presentity_aor {
                    let response =
                        sip_uas::UserAgentServer::create_response(request, 403, "Forbidden");
                    handle.send_final(response).await;
                    return Ok(());
                }

                info!(
                    aor = %update.aor,
                    state = %update.state,
                    "Handling initial PUBLISH"
                );

                let etag = self
                    .presence
                    .store_publish(
                        &update.aor,
                        update.state,
                        update.note.clone(),
                        &tenant,
                        expires,
                    )
                    .await;

                // Update aggregated presence state (if composition is disabled,
                // this is the primary update; if enabled, store_publish already recomposed)
                let info = self
                    .presence
                    .update_presence(update, &tenant)
                    .await
                    .context("Failed to update presence from PUBLISH")?;

                fcp_presence::events::publish_received(&None, &info.aor, info.state, &tenant).await;

                Self::send_publish_ok(request, handle, &etag, expires).await;
                self.spawn_notify_watchers(&info.aor, tenant);
            }

            // Refresh PUBLISH: no body, SIP-If-Match present
            (false, Some(old_etag)) => {
                if expires == 0 {
                    // Remove PUBLISH
                    match self.presence.remove_publish(old_etag).await {
                        Ok(()) => {
                            debug!(etag = %old_etag, "PUBLISH removed (Expires: 0)");
                            let mut response =
                                sip_uas::UserAgentServer::create_response(request, 200, "OK");
                            let _ = response.headers_mut().push(
                                smol_str::SmolStr::new("Expires"),
                                smol_str::SmolStr::new("0"),
                            );
                            handle.send_final(response).await;
                        }
                        Err(_) => {
                            let response = sip_uas::UserAgentServer::create_response(
                                request,
                                412,
                                "Conditional Request Failed",
                            );
                            handle.send_final(response).await;
                        }
                    }
                } else {
                    // Refresh expiry
                    match self.presence.refresh_publish(old_etag, expires) {
                        Ok(new_etag) => {
                            Self::send_publish_ok(request, handle, &new_etag, expires).await;
                        }
                        Err(_) => {
                            let response = sip_uas::UserAgentServer::create_response(
                                request,
                                412,
                                "Conditional Request Failed",
                            );
                            handle.send_final(response).await;
                        }
                    }
                }
            }

            // Modify PUBLISH: body present, SIP-If-Match present
            (true, Some(old_etag)) => {
                let update = self
                    .presence
                    .parse_pidf(body)
                    .context("Failed to parse PIDF XML from PUBLISH body")?;

                info!(
                    aor = %update.aor,
                    state = %update.state,
                    etag = %old_etag,
                    "Handling modify PUBLISH"
                );

                match self
                    .presence
                    .modify_publish(old_etag, update.state, update.note.clone(), expires)
                    .await
                {
                    Ok(new_etag) => {
                        let info = self
                            .presence
                            .update_presence(update, &tenant)
                            .await
                            .context("Failed to update presence from PUBLISH")?;

                        fcp_presence::events::publish_received(
                            &None, &info.aor, info.state, &tenant,
                        )
                        .await;

                        Self::send_publish_ok(request, handle, &new_etag, expires).await;
                        self.spawn_notify_watchers(&info.aor, tenant);
                    }
                    Err(_) => {
                        let response = sip_uas::UserAgentServer::create_response(
                            request,
                            412,
                            "Conditional Request Failed",
                        );
                        handle.send_final(response).await;
                    }
                }
            }

            // No body, no SIP-If-Match → meaningless per RFC 3903
            (false, None) => {
                let response =
                    sip_uas::UserAgentServer::create_response(request, 400, "Bad Request");
                handle.send_final(response).await;
            }
        }

        Ok(())
    }

    async fn notify_watchers(&self, aor: &str, tenant_id: &TenantId) -> Result<()> {
        let watchers = self.presence.get_watchers_for_tenant(aor, tenant_id);

        if watchers.is_empty() {
            return Ok(());
        }

        debug!(
            aor = %aor,
            count = watchers.len(),
            "Notifying watchers of presence change"
        );

        // Pre-generate XML bodies once per event package to avoid redundant
        // regeneration across N watchers for the same AOR.
        let pidf_body = self
            .presence
            .generate_pidf_for_tenant(aor, tenant_id)
            .unwrap_or_else(|| {
                fcp_presence::pidf::generate_pidf(
                    aor,
                    &fcp_presence::PresenceState::Closed,
                    None,
                    None,
                )
            });
        let dialog_body = self
            .presence
            .generate_dialog_info_for_tenant(aor, tenant_id);
        let winfo_body = self
            .presence
            .generate_watcherinfo_for_tenant(aor, tenant_id)
            .unwrap_or_else(|e| {
                warn!(error = %e, "Failed to generate watcherinfo XML");
                "<watcherinfo xmlns=\"urn:ietf:params:xml:ns:watcherinfo\" version=\"0\" state=\"full\"></watcherinfo>".to_string()
            });

        for watcher in &watchers {
            let sub_state = Self::subscription_state_active(watcher);
            let (event, content_type, body) = match watcher.event_package.as_str() {
                "dialog" => ("dialog", "application/dialog-info+xml", &dialog_body),
                "presence.winfo" => ("presence.winfo", "application/watcherinfo+xml", &winfo_body),
                _ => ("presence", "application/pidf+xml", &pidf_body),
            };
            self.enqueue(Delivery {
                watcher: watcher.clone(),
                subscription_state: sub_state,
                event,
                content_type,
                body: body.clone(),
            });
        }

        Ok(())
    }

    async fn send_terminated_notifies(
        &self,
        watchers: &[fcp_presence::Watcher],
        reason: &str,
    ) -> Result<()> {
        let sub_state = format!("terminated;reason={reason}");
        // All at once, and not waited on past a few seconds: a watcher that
        // is gone would otherwise hold a shutdown (or the expiry sweep) for
        // its whole transaction timeout.
        let sends = watchers.iter().map(|watcher| {
            let sub_state = &sub_state;
            async move {
                if let Err(e) = self.send_notify_to_watcher(watcher, sub_state).await {
                    warn!(
                        watcher = %watcher.watcher_aor,
                        error = %e,
                        "Failed to send terminated NOTIFY"
                    );
                }
            }
        });
        if tokio::time::timeout(TERMINATED_NOTIFY_WAIT, futures::future::join_all(sends))
            .await
            .is_err()
        {
            warn!(
                count = watchers.len(),
                "Not every terminated NOTIFY was answered in time"
            );
        }
        Ok(())
    }

    fn is_busy(&self, tenant_id: &TenantId, extension: &str) -> bool {
        // In do not disturb or on a call, by the person's presence; a
        // chosen Busy or Away is not skipped (`docs/PRESENCE.md` §2).
        self.people
            .as_ref()
            .is_some_and(|people| people.unavailable(tenant_id, extension))
    }
}

// ============================================================================
// Tests
// ============================================================================

/// What this node grants a watcher: `configured` is what the presence
/// configuration allows for what was asked, and `drain_cap` is the ceiling
/// a draining node puts on any binding it grants
/// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6), so the watcher refreshes
/// soon and is placed on a node that is serving.
///
/// A request for zero is an unsubscribe and stays zero: a watcher leaving
/// must not be handed a subscription, the way a device deregistering must
/// not be handed a registration. The configured range's minimum would
/// otherwise lift it.
fn granted_subscribe_expiry(requested: u32, configured: u32, drain_cap: Option<u32>) -> u32 {
    if requested == 0 {
        return 0;
    }
    match drain_cap {
        Some(cap) if cap > 0 => configured.min(cap),
        _ => configured,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_presentity_has_a_rate_of_its_own() {
        // `docs/SETTINGS_AUDIT.md` §2.4: before, a presentity was held to
        // the per-address rate.
        let rates = super::LimiterRates {
            subscribe_per_ip: 1,
            subscribe_per_aor: 3,
            publish_per_ip: 1,
            publish_per_aor: 2,
        };
        let limiters = super::Limiters::new(rates);
        for phone in ["10.0.0.1", "10.0.0.2", "10.0.0.3"] {
            assert!(limiters.subscribe(phone, "alice@example.com"), "{phone}");
        }
        assert!(!limiters.subscribe("10.0.0.4", "alice@example.com"));
        assert!(!limiters.subscribe("10.0.0.1", "bob@example.com"));
        assert!(limiters.subscribe("10.0.0.5", "bob@example.com"));

        assert!(limiters.publish("10.0.0.1", "alice@example.com"));
        assert!(limiters.publish("10.0.0.2", "alice@example.com"));
        assert!(!limiters.publish("10.0.0.3", "alice@example.com"));

        // A changed rate makes its limiter again; the others keep counting.
        let changed = limiters.changed_to(super::LimiterRates {
            subscribe_per_aor: 10,
            ..rates
        });
        assert!(changed.subscribe("10.0.0.6", "alice@example.com"));
        assert!(!changed.publish("10.0.0.7", "alice@example.com"));
    }

    use super::*;

    /// What a watcher is granted, serving and draining
    /// (`docs/CAPACITY_AND_SURVIVABILITY.md` §6).
    mod subscribe_expiry {
        use super::*;

        #[test]
        fn a_serving_node_grants_what_its_configuration_allows() {
            assert_eq!(granted_subscribe_expiry(3600, 3600, None), 3600);
            assert_eq!(granted_subscribe_expiry(10, 60, None), 60, "the minimum");
        }

        #[test]
        fn a_draining_node_grants_no_more_than_its_cap() {
            assert_eq!(granted_subscribe_expiry(3600, 3600, Some(60)), 60);
        }

        #[test]
        fn a_draining_node_never_lengthens_a_subscription() {
            assert_eq!(granted_subscribe_expiry(30, 30, Some(60)), 30);
        }

        #[test]
        fn a_cap_of_zero_is_no_cap() {
            assert_eq!(granted_subscribe_expiry(3600, 3600, Some(0)), 3600);
        }

        /// An unsubscribe is answered as it arrived, draining or not — the
        /// configured minimum would otherwise turn "I am leaving" into a
        /// subscription of a minute.
        #[test]
        fn an_unsubscribe_is_granted_nothing() {
            assert_eq!(granted_subscribe_expiry(0, 60, None), 0);
            assert_eq!(granted_subscribe_expiry(0, 60, Some(60)), 0);
        }
    }

    #[test]
    fn test_extract_aor_sip_uri() {
        assert_eq!(
            extract_aor("sip:alice@example.com"),
            Some("alice@example.com".to_string())
        );
    }

    #[test]
    fn test_extract_aor_sip_uri_with_port() {
        assert_eq!(
            extract_aor("sip:alice@example.com:5060"),
            Some("alice@example.com".to_string())
        );
    }

    #[test]
    fn test_extract_aor_display_name() {
        assert_eq!(
            extract_aor("\"Alice\" <sip:alice@example.com>"),
            Some("alice@example.com".to_string())
        );
    }

    #[test]
    fn test_extract_aor_sips() {
        assert_eq!(
            extract_aor("sips:bob@secure.example.com"),
            Some("bob@secure.example.com".to_string())
        );
    }

    #[test]
    fn test_extract_aor_bare() {
        assert_eq!(
            extract_aor("alice@example.com"),
            Some("alice@example.com".to_string())
        );
    }

    #[test]
    fn test_extract_aor_no_at() {
        assert_eq!(extract_aor("5060"), None);
    }
}
