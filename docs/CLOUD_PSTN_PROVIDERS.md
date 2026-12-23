# Cloud PSTN providers (D8 finding 85)

Designed 2026-12-01; every recommendation in §7 agreed 2026-12-02. D8 asked for Twilio and Telnyx in the admin: connect an
account, buy numbers or bring in the ones already on it, and have calls work
without a visit to the provider's console.

Today an operator does all of that by hand, twice over:

- **At the provider.** Make an Elastic SIP trunk (Twilio) or a SIP connection
  and an outbound voice profile (Telnyx). Point its origination at FCP's
  address. Allow FCP's addresses or give it credentials. Buy numbers in the
  console and attach each one to the trunk. Register each number's emergency
  address.
- **In FCP.** Make a trunk with the provider's termination host, its signalling
  ranges, credentials and `send_e164`. Then type each number into the Phone
  Numbers page, one at a time, with the provider's name in the free-text
  Carrier box.

Nothing in FCP knows the two halves belong together, so either side drifts
without anyone noticing.

## 1. What there is

**Numbers** (`fcp_core::phone_number`, migration 004, `/v1/phone-numbers`):
- **Fields.** A number has an E.164, a state (`Available`, `Unassigned`,
  `Assigned`, `Reserved`, `Active`, `Quarantine`, `Ported`), an E911 address
  and callback, `cnam`, a `location_id` and a `site_id`. Its "carrier metadata"
  (`carrier`, `lrn`, `ocn`, `rate_center`, `lata`) is free text that nothing on
  the call path reads.
- **The "available pool" is internal.** `GET /phone-numbers/available` and
  `POST /{id}/purchase` move a row that has no tenant to the caller's tenant.
  The API offers no way to fill the pool; the only thing that sets `Available`
  is a release.
- **States are not enforced.** The call path finds a number by E.164 whatever
  its state.
- **Nothing records which provider account owns a number,** or under which id.

**Porting.** `fcp_core::porting` (`PortRequest`, `PortingManager`) and the
`port_requests` table exist, but nothing has a route, a page or a caller.
`docs/NUMBER_PORTING.md` calls it complete; it is a model only.

**Trunks** (`docs/TENANT_TRUNKS.md`, `fcp_core::Trunk`):
- **Already enough for either provider.** A trunk carries `hosts` as a
  failover list (a domain stays in the Request-URI), `inbound_sources` (CIDRs),
  digest `credentials` with a sealed password, `register`, TLS with `verify_tls`,
  `srtp`, `send_e164` ("what a carrier like Twilio requires"),
  `caller_id_override`, `emergency_capable`, `site_id` and the rest. A real
  Twilio Elastic SIP trunk was carried this way on D8
  (`docs/DEEP_TESTING.md`).
- **Inbound** (`Handler::inbound_trunk`, `trunk_ingress::choose_inbound`):
  - The trunk is recognised by the source address (`TrunkSet::inbound_from`),
    or by a registered trunk's account named in the Request-URI.
  - The dialled number is the Request-URI or To user, normalised.
  - The tenant is the owner of the number. A platform trunk carries any
    tenant's number.
- **Outbound.** The tenant's trunks are tried first, then the platform's,
  unless `platform_trunk_fallback = false`; LCR orders them.
- **Platform trunks exist only in each node's TOML** (`[[trunks]]`). Storing a
  trunk without a tenant is refused ("a platform trunk has no tenant and cannot
  be stored"), and `/v1/trunks` always makes a tenant's trunk.

**Calling a provider's API with sealed secrets.** This has been done three
times, all in the same shape:
- **Redirection** (`fcp_api_core::redirection`, migration 104): a
  `RedirectionConnector` trait over Yealink RPS and Poly ZTP, one account per
  tenant and service with its secret sealed, base URLs in
  `[api.redirection]` so tests can point them at `fcp_testkit::redirection`
  stand-ins, and `check` and `sync` routes.
- **Speech accounts** (`docs/TENANT_SPEECH.md`): the platform's accounts
  offered to tenants beside each tenant's own, with keys sealed and re-sealed
  for sites.
- **Email relays** (`docs/VOICEMAIL_PIN_AND_EMAIL.md` E1): the platform's
  relay and a tenant's own, the password write-only, and a test.

Every sealed column is listed in `SEALED_COLUMNS` so key rotation reaches it.

**E911.** Addresses are stored on numbers and validated by `[e911.validator]`
(basic, or an HTTP provider). Nothing registers an address with the carrier,
and FCP relies on the carrier already holding it (`docs/E911.md`). "Named
carrier adapters" were deferred in E911 block 2.

**CNAM.** `number.cnam` and a line's `outbound_cnam` are stored and shown, but
nothing sends them anywhere.

**Billing.** Rate plans price minutes for tenants. A provider's cost appears
only as `LcrRoute.cost_per_minute`, which orders routes. Nothing records a
number's monthly price.

**Sites.** A number with `site_id` arrives at the cloud and is sent down that
site's link (`route_to_site`). That works unchanged for a number bought from a
provider, because the provider delivers to the cloud.

## 2. The providers

These are the facts the model rests on, from the providers' API documentation
as of 2026-12-01.

| | Twilio | Telnyx |
|---|---|---|
| API auth | Basic: Account SID and Auth Token, or an API key (`SK…`) and secret | Bearer: an API v2 key |
| Accounts per customer | Subaccounts (`POST /2010-04-01/Accounts`); main credentials reach them | Managed accounts, only once Telnyx approves |
| The trunk | Elastic SIP Trunk (`trunking.twilio.com/v1/Trunks`) with `OriginationUrls` (up to 10, `;transport=tls`), `IpAccessControlLists`, `CredentialLists`; termination at `<name>.pstn.twilio.com` | A credential, IP or FQDN connection (`/v2/*_connections`) plus an outbound voice profile (none means no outbound calls) |
| Number → trunk | `TrunkSid` on the number | `connection_id` on the number or the order |
| Search | `AvailablePhoneNumbers/{ISO}/Local|TollFree|Mobile`, with `address_requirements` per number and no price | `/v2/available_phone_numbers`, with `cost_information` (upfront and monthly) |
| Buy | `POST IncomingPhoneNumbers`, synchronous; `AddressSid`/`BundleSid` where required | `POST /v2/number_orders`, asynchronous (`pending`, then `success` or `failure`) |
| Inbound DNIS | Always `+E.164` (also in `Diversion`) | `e164` without `+` by default; `inbound.dnis_number_format = "+e164"` |
| Outbound Request-URI | `+E.164` or 400 | E.164 |
| Outbound caller ID | Only a number on the account or a verified caller ID | Any number; attested A if owned, B if not |
| Outbound auth | IP ACL and/or credential list (both enforced when both set) | Credential connection: digest (407), no registration needed to call out; IP connection: a token, a tech prefix or `P-Charge-Info` |
| TLS/SRTP | `Secure` on the trunk refuses anything else; origination SRTP is AES_CM_128_HMAC_SHA1_80 only | `transport_protocol = TLS` and `encrypted_media = SRTP` |
| E911 | An address with `EmergencyEnabled`, then `EmergencyAddressSid` on the number; registration asynchronous (`emergency_address_status`); changed by clearing first | `POST /v2/addresses`, then `…/actions/enable_emergency`; `emergency_status` asynchronous; dynamic E911 by `Geolocation` |
| CNAM out | Trust Hub products (business profile, beta, US long codes) | `cnam_listing` on the number's voice settings |
| Regulatory | Regulations and Bundles (beta), Addresses | Requirement groups (mandatory in CH, DK, IE, IT, NO, PT, SE) |
| Porting | Port In API: beta, US only | Porting orders: generally available, US/CA |
| Webhook signatures | HMAC-SHA1 keyed by the Auth Token, over the exact URL | Ed25519 over the timestamp and the raw body |
| A test mode | Test credentials and magic numbers, but not for trunking | None |

## 3. The model

### 3.1 A provider account

`pstn_accounts` holds one row per connected account, kept by whoever pays:

- `owner`: the platform (`tenant_id` null) or one tenant.
- `provider`: `twilio` or `telnyx`.
- `name`, plus `credentials` sealed as one JSON document:
  - Twilio: the account SID, plus an API key SID and secret, or the Auth Token.
  - Telnyx: the API key.
- `status`: `ok`, `failing` (with the reason) or `unchecked`, and
  `checked_at`.

Credentials are write-only; leaving them out of an update keeps the old ones,
as for redirection accounts. A check reads the account (Twilio `GET
Accounts/{Sid}`, Telnyx `GET /v2/balance`) and says what is wrong in the
provider's own words.

**Twilio: an API key, not the Auth Token** (v0.25.863). The Auth Token opens
the whole account, and it can only be rotated, never taken back on its own.
The admin UI offers a Twilio API key first. Twilio has three kinds:

- **Main:** the same as the Auth Token.
- **Standard:** everything but the account itself and its keys (`/Accounts`,
  `/Keys`). This is the one to use.
- **Restricted:** only the permissions it is given. It does not work for
  FCP, because Twilio has no permissions for the Elastic SIP Trunking API
  (`trunking.twilio.com`), so it cannot make, look at or repair a
  connection. Its permission list also has no reading of addresses, and no
  credentials inside a credential list.

A Standard key may not read `Accounts/{Sid}`, so an account given an API key
is checked on what FCP does with it: listing the trunks (`GET /v1/Trunks`),
then the numbers (`GET IncomingPhoneNumbers`). A key refused either says so,
and names the Standard key. The account's name is not known with a key; the
UI shows its SIDs (`AC… (key SK…)`) instead.

A **platform account** is the operator's, offered to tenants the way the
platform's speech providers are (Q1). The platform administrator sets, per
tenant:
- whether the tenant may buy numbers from it;
- how many numbers the tenant may hold on it (`max_numbers`).

The tenant sees "numbers from the platform", never the credentials.

A **tenant's own account** is the tenant administrator's, under a new
permission `pstn_manage`. Buying on it spends the tenant's money, so it needs
`pstn_manage` too, not the existing number permissions (Q7).

### 3.2 A connection: both halves made at once

Connecting an account makes its **connection**: the provider's trunk and FCP's
trunk, made together and remembered together (`pstn_connections`: the account,
the provider's object ids, and FCP's `trunk_id`).

**At the provider:**

- **Twilio.** FCP makes:
  - an Elastic SIP trunk named `fcp-<id>` with `DomainName fcp-<id>.pstn.twilio.com`;
  - origination URLs to FCP's SIP edge (§3.3), in order and with
    `;transport=tls` when TLS is on;
  - a credential list with a generated username and a strong password, which
    is the only termination auth (Q3).
- **Telnyx.** FCP makes:
  - a credential connection with the same kind of generated credentials,
    `inbound.dnis_number_format = "+e164"`,
    `inbound.ani_number_format = "+E.164"`, FCP's codecs, and TLS and SRTP
    when TLS is on;
  - an outbound voice profile limited to the countries the account is allowed
    to call (Q6);
  - FCP's edge given as the connection's inbound target (an FQDN connection
    when Telnyx should not need a registration; Q3).

**In FCP.** A trunk, marked `provider_managed` so the Trunks page shows it
read-only with a link to its account:
- `hosts`: the termination host (`fcp-<id>.pstn.twilio.com`, `sip.telnyx.com`).
- `credentials`: the generated ones, sealed as any trunk password.
- `inbound_sources`: the provider's published signalling ranges for the
  account's region. A built-in list per provider and region ships with FCP and
  can be overridden in `[pstn]`.
- `send_e164 = true`.
- TLS and SRTP when TLS is on; `emergency_capable = true`.

A connection owned by a tenant makes a **tenant trunk**. A connection on the
platform's account makes a **platform trunk**, which the database cannot hold
today. Phase P2 adds platform trunks to the database: `tenant_id` null, made
only by a platform administrator, and loaded by every node beside its TOML
trunks. `choose_inbound` already gives a platform trunk's call to the number's
owner, and outbound already falls back to the platform's trunks.

**Drift.** A sweep compares each connection with what it should be every hour
and on request (`…/check`): origination URLs, credentials, the trunk's
existence, and each number's `TrunkSid`/`connection_id`. Differences are shown
by name. **Repair** puts them back, and nothing is changed without that request.
Deleting a connection removes both halves. It is refused while numbers are
attached, unless they are detached or released first.

### 3.3 FCP's address for providers

Providers need an address they can reach. A new `[pstn]` section in the
admin's configuration says what it is:
- `edge_uris`: an ordered list such as
  `["sip:sip1.example.com:5061;transport=tls", …]`, normally the SBC or the
  proxy in front of the call managers;
- `tls`: whether to ask for TLS and SRTP. It defaults to on when every edge URI
  is `transport=tls` (Q4).

The admin refuses to make a connection without `edge_uris` and says why.

### 3.4 Numbers from a provider

New columns on `phone_numbers`:
- `pstn_account_id` and `provider_number_id` (Twilio `PN…`, Telnyx's id);
- `provider_state`: `ordering`, `active`, `failed` with a reason, or `releasing`;
- `monthly_cost` and `currency`, where the provider says;
- `capabilities` (voice, SMS, MMS, fax), as the provider reports them.

`carrier` is filled with the provider's name.

- **Search.** `GET /pstn/numbers/search` asks the provider directly, by
  country, type, area code, contains and locality, and returns each candidate
  with what buying it requires:
  - nothing;
  - an address, taken from one of the tenant's locations;
  - a regulatory bundle or requirement group, which v1 accepts only as an id
    already approved at the provider (Q5).

  Telnyx gives a price with each result. For Twilio, FCP reads the country's
  prices once a day from the Pricing API.
- **Buy.** `POST /pstn/numbers` with the numbers chosen.
  - Twilio buys at once with `TrunkSid` set.
  - Telnyx places an order with `connection_id` set. Its numbers are kept as
    `ordering`, in state `Reserved`, until the sweep (every 30 s while any
    order is pending) sees the order complete.
  - A number that fails is kept as `failed` with the provider's reason until
    the user dismisses it.
  - A platform account refuses beyond the tenant's `max_numbers`.
  - Each purchase is in the audit log with the price shown when it was bought.
- **Import.** `GET /pstn/accounts/{id}/numbers` lists what the account holds,
  each one marked as in FCP already, elsewhere, or new. `POST …/import`
  brings the chosen ones into a tenant (on a platform account, the tenant is
  named per number) and attaches each one to the connection.
  - A number attached to another trunk or application at the provider is
    imported only when the user confirms moving it, since that takes it away
    from wherever it rang before.
- **Release.** `POST /phone-numbers/{id}/release` on a provider's number asks
  for the number typed back. It then releases the number at the provider and
  deletes the row. This cannot be undone, and the provider may give the number
  to someone else at once.
- **Detach** leaves the number at the provider and removes it from FCP.
- **Inbound needs no change.** The dialled number arrives as `+E.164` from
  both providers once Telnyx is set to `+e164`, and `choose_inbound` finds its
  owner.

### 3.5 Outbound caller ID on Twilio

Twilio refuses a caller ID that is not a number on the account. That catches
two cases FCP produces today:
- a forwarded call carrying the original caller's number;
- a user whose line number is on another trunk.

The connection keeps the set of the account's numbers. When the caller ID about
to be sent is not among them, the trunk sends the forwarding user's own number
or the tenant's main number, and puts the original in `Diversion` (Q8). Telnyx
accepts any caller ID and attests it B, so the substitution is not applied
there.

### 3.6 Emergency addresses and CNAM

When a provider's number has an `e911_address`, FCP registers it with the
provider:
- Twilio: an `EmergencyEnabled` address, then `EmergencyAddressSid` on the
  number. A change means clearing the old one, waiting for `unregistered`,
  then setting the new one.
- Telnyx: an address, then `enable_emergency`.

The provider's answer is kept as `emergency_status` (`registering`,
`registered`, `failed` with its reason) and shown beside the validation the
number already has. `activate()` also requires `registered` for a provider's
number (Q9). The provider's verdict on an address (MSAG for the US) is final.
The existing validator remains for numbers that belong to no provider.

`cnam` is sent as Telnyx's `cnam_listing` when set. Twilio's CNAM needs a
Trust Hub business profile and stays manual (§6).

### 3.7 Sites

Nothing changes for a site. A provider delivers its number to the cloud, and
the cloud sends it down the site's link as today. A site with its own provider
account (calls in and out locally, surviving the link) is out of scope (§6).

## 4. The API

| Route | Permission | What |
|---|---|---|
| `GET/POST /system/pstn/accounts`, `GET/PUT/DELETE …/{id}` | platform admin | The platform's accounts |
| `PUT /system/pstn/accounts/{id}/tenants/{tenant}` | platform admin | May a tenant buy, and its `max_numbers` |
| `GET/POST /pstn/accounts`, `GET/PUT/DELETE …/{id}` | `pstn_manage` | A tenant's own accounts; the platform's offered ones listed read-only |
| `POST /pstn/accounts/{id}/check` | as the account | The credentials, the connection and drift |
| `POST /pstn/accounts/{id}/connection`, `…/repair`, `DELETE …` | as the account | Make, repair or remove both halves |
| `GET /pstn/numbers/search` | `pstn_manage` | Candidates from an account, with requirements and price |
| `POST /pstn/numbers` | `pstn_manage` | Buy |
| `GET /pstn/accounts/{id}/numbers`, `POST …/import` | as the account | What the account holds; import |
| `POST /phone-numbers/{id}/release`, `…/detach` | `pstn_manage` for a provider's number | Release at the provider, or let go in FCP only |

Events: `pstn.number_bought`, `pstn.number_failed`, `pstn.number_released`,
`pstn.connection_drifted`, `pstn.account_failing`,
`pstn.emergency_registration_failed`.

UI:
- **Providers** page under Telephony: accounts, connection health with Repair,
  and, for a platform administrator, the tenants allowed.
- **Phone Numbers** gains "Buy numbers" (search, requirements, price, buy),
  "Import from a provider", the provider's state and emergency registration
  per number, and Release and Detach.

## 5. Phases

**P0 — Fixtures for both providers (no FCP behaviour).**
`fcp_testkit::pstn::{StandInTwilio, StandInTelnyx}` are axum servers that
speak the routes FCP uses, with each provider's auth and the asynchronous parts
(Telnyx orders, emergency registration) on a clock the test drives. Neither
provider can be tested live without spending money, and Twilio's test
credentials cannot reach trunking. Base URLs go in `[pstn.providers]` so tests
point them at the stand-ins.

*Done (v0.25.721):* `crates/fcp-testkit/src/pstn.rs`.
- **`StandInTwilio`** serves the 2010-04-01 API, Elastic SIP Trunking and
  Pricing on one URL, under Basic auth with the Auth Token or an API key. It
  covers:
  - available numbers with their `address_requirements`, prices, and buying
    with an address where one is required;
  - owned numbers with paging, `TrunkSid` taking a number from where it rang,
    and release;
  - addresses;
  - emergency registration that is changed only by clearing first;
  - trunks, origination URLs (no `sips:`, at most 10), and credential lists
    with Twilio's password rule.
- **`StandInTelnyx`** serves API v2 under a bearer key. It covers:
  - search with `cost_information`, and number orders pending until
    `settle()`;
  - owned numbers by page and filter;
  - credential and FQDN connections (SRTP only over TLS; a connection with
    numbers on it cannot be deleted) and outbound voice profiles (US and CA
    by default);
  - addresses, `enable_emergency`, and CNAM listings.
- **For tests,** both stand-ins have `throttle`, `refuse_next`, the
  provider's emergency failures, and the request log.
- **Proved** by `crates/fcp-testkit/tests/pstn.rs`.
- `[pstn.providers]` lands with its first reader, in P1.

**P1 — Accounts.**
- Migration 180: `pstn_accounts`, with credentials in `SEALED_COLUMNS`.
- `fcp_core::pstn`.
- The `PstnProvider` trait (`check`, `search`, `buy`, `order_status`,
  `list_numbers`, `attach`, `release`, `ensure_connection`,
  `describe_connection`, `register_emergency`, `emergency_status`), with Twilio
  and Telnyx implementations in `fcp_api_core::pstn`.
- The account routes and `pstn_manage`.
- Proved against the stand-ins.

*Done (v0.25.722):*
- **Migration 180:** `pstn_accounts` (credentials one sealed JSON document,
  in `SEALED_COLUMNS`; one name per owner) and `pstn_account_tenants` (a
  platform account's offers: `may_buy`, `max_numbers`).
- **`fcp_core::pstn`:** `PstnCredentials` (Twilio by Auth Token or API key,
  Telnyx by key; checked, never in `Debug`), `PstnAccountSettings`
  (`allowed_countries`, default US and CA; `tls` to override `[pstn]`),
  `PstnAccountStore`. `[pstn.providers]` on the admin
  (`fcp_core::PstnProvidersConfig`, the providers' own URLs by default).
- **`fcp_api_core::pstn`:** the `PstnProvider` trait, with
  `remove_connection` beside the methods above, and `drift()` naming each
  difference between a connection and what it should be.
  - **Twilio** sends to the 2010-04-01 API, Elastic SIP Trunking and
    Pricing. Pricing is read on each search; the daily cache is P3's.
  - **Telnyx**'s connection is an **FQDN connection** with digest
    credentials for outbound and FCP's edge as its FQDNs (`/v2/fqdns`, added
    to the stand-in), so inbound needs no registration (Q3).
  - A 429 is waited out (`Retry-After`, else 250 ms doubling) three times.
  - A refusal is the provider's words prefixed with its name ("Twilio:
    Authenticate").
  - A Telnyx address takes the name's first word and the rest as the person;
    P4 may give it a contact.
- **Routes:** `/system/pstn/accounts` (platform administrators) and
  `/pstn/accounts` (`pstn_manage`, held by `tenant_admin` alone, Q7).
  - Making an account, or giving it new credentials, asks the provider
    first: credentials it refuses are a 400 in its words, and nothing is
    kept. A provider that cannot answer leaves the account `unchecked` with
    the reason.
  - A tenant lists its own accounts, then the platform's offered to it, each
    with its `offer` and without its SID or settings. Changing, removing or
    checking one of the platform's through the tenant's routes is 403.
  - The platform's accounts are checked at `/system/pstn/accounts/{id}/check`,
    not through the tenant's route. Offers are listed and withdrawn under
    `…/tenants`.
- **Events:** the `pstn.*` events, `pstn.account_failing` among them, come
  in P3 with the rest.
- **Proved by:**
  - `fcp-api-core/tests/pstn_providers.rs`, every method against both
    stand-ins: throttling, refusals, idempotent and repaired connections,
    Twilio's clear-then-set, and Telnyx refusing to delete a connection with
    numbers on it;
  - `api_postgres/pstn.rs`, the routes: the check, offers, tenant isolation,
    and the roles.

**P2 — Connections.**
- Platform trunks in the database, loaded by every node.
- `[pstn] edge_uris`, `tls` and the provider ranges.
- `ensure_connection` making both halves; `provider_managed` trunks.
- Drift and repair.
- The Twilio caller ID rule (§3.5).
- Proved by calls: a test phone stands in for the provider's SIP side, calls
  arrive at FCP from the provider's range and are taken, and calls go out with
  the generated credentials.

P2 is done in two parts: P2a makes the two halves, P2b proves them with calls
and adds the caller ID rule.

*P2a done (v0.25.724):*
- **Migration 181:** `trunks.tenant_id` may be null (a platform trunk, one
  name each among the platform's), `trunks.pstn_account_id` (the account
  whose connection keeps the trunk; an account is not removed before its
  connection), and `pstn_connections` (the provider's object ids, FCP's
  `trunk_id`, the last look's `drift`). The sync journal skips a row with
  no tenant, so a platform trunk never reaches a site.
- **Every node loads the platform's stored trunks** beside its own
  `[[trunks]]` (`TrunkSet::platform()`), for routing out and for knowing
  calls in. The cloud SBC keeps, besides the sites' links, the platform's
  stored trunks and every trunk a connection made, a tenant's included:
  the provider sends a connection's calls to the edge, which must know
  them.
- **`[pstn]` on the admin:** `edge_uris` (no connection without them;
  checked as SIP URIs), `tls` (unset: on when every edge URI asks for TLS),
  and `[pstn.ranges]` `twilio`/`telnyx` replacing the built-in lists.
- **The built-in ranges** (`fcp_core::pstn::signalling_ranges`), every
  region together, as the providers published them on 2026-12-03:
  - **Twilio:** the eight /30 signalling gateways.
  - **Telnyx:** the proxies of each region, plus the Middle East's
    addresses from before and after its move on 2026-12-09 and the /24
    Telnyx asks to be allowed there.
- **`fcp_api_core::pstn_connection`:**
  - **`make`:** the provider's half with new digest credentials
    (`fcp<id><random>`, 28 characters with both cases and digits), then
    FCP's trunk. The trunk dials the termination host the provider
    reports, takes calls from the ranges, and has `send_e164`,
    `emergency_capable`, TLS with SRTP required when `tls`, and the
    account's id. If the trunk cannot be kept, the provider's half is taken
    back.
  - **`look`:** the provider's drift (`drift()`) plus FCP's (the trunk
    gone, disabled, dialling elsewhere, other credentials, other ranges,
    TLS), each named and kept.
  - **`repair`:** the provider's objects are reused where they are still
    there and the trunk is rewritten. A trunk that is gone is made again
    with new credentials, because Twilio keeps a username's first password.
  - **`remove`:** both halves, refused while the provider has numbers on
    the connection.
- **Routes:** `GET`/`POST`/`DELETE` `…/accounts/{id}/connection` and
  `POST …/connection/repair`, under `/system/pstn` for the platform's
  accounts and `/pstn` (`pstn_manage`) for a tenant's own. An account's
  `…/check` looks at its connection too, once the credentials work. The
  trunks API shows `pstn_account_id` and refuses to change or delete such
  a trunk (409); a copy of one is the tenant's own.
- **The sweep:** `fcp-admin` looks at every connection of an account that
  is not failing, once an hour under `fcp:pstn-drift`. It keeps what
  differs and changes nothing.
- **Proved by** `api_postgres/pstn.rs`
  (`a_connection_is_both_halves_made_and_kept_together`, against both
  stand-ins) and `fcp-sbc-core`'s trunk set tests.

*P2b done (v0.25.725, siphon-rs v2026.12.03):*
- **A trunk calls out with its own account.** Until now, a call manager
  answered a carrier's 401 or 407 only with credentials from its own
  `[[trunks]]`, read once at startup and looked up by the challenge's
  realm. A trunk kept in the database (every tenant trunk, and every
  connection's) could not authenticate, and two accounts at one carrier
  share its realm, so a realm cannot choose between them. siphon-uac 0.10.0
  adds `InviteOptions::credentials`. Each trunk leg's `TrunkEgress` carries
  its trunk's account (`TrunkAccount`, its password never printed), and so
  does each emergency attempt; they answer the challenge to that INVITE.
- **The caller ID rule (§3.5, Q8).** A connection's Twilio trunk keeps the
  account's numbers (`trunks.owned_numbers`, in migration 181), written
  when it is made or repaired and refreshed by each look. Telnyx takes any
  caller ID, so its trunks keep none. At egress, `TrunkEgress::keep_to_owned`
  replaces a caller ID outside them with the forwarding user's own number
  when the carrier accepts it (the forward's `Diversion` already names
  them), else the tenant's main number with the original in
  `Diversion: …;reason=unknown`. With neither accepted, the leg goes as it
  is. Emergency calls and withheld callers are left alone.
- **The tenant's main number** is `TenantCalling::main_number` (decided
  2026-12-03, over a setting on the account: a platform account is shared
  by tenants). It is E.164, and the API refuses one that is not the
  tenant's own.
- **The test phone stands in for a carrier's termination:**
  `Phone::challenge_invites(realm, username, password)` answers a 407 and
  accepts only a digest that proves the account.
- **Proved by** `fcp-call-manager/tests/trunks.rs`
  (`a_provider_connections_trunk_carries_calls_both_ways`):
  - a platform trunk kept with no tenant, on a node with no `[[trunks]]`,
    challenged and answered with its own account;
  - the main number presented, with Alice's in a `Diversion`, and the
    forwarder's number on Bob's forward;
  - a call from the provider's range taken as Acme's on that trunk.

  Also by `trunk_egress`'s unit tests and siphon-uac's
  `an_invites_own_credentials_answer_its_challenge`.

**P3 — Numbers.**
- Migration 182: the `phone_numbers` columns.
- Search with requirements and prices; buying (Twilio synchronous, Telnyx
  orders swept); import with confirmation of moves; release and detach.
- The tenant's `max_numbers` on a platform account.
- Events and audit.

*Done (v0.25.726):*
- **Migration 182:** `phone_numbers.pstn_account_id` and `provider`, one
  JSON document (`fcp_core::phone_number::ProviderDetails`):
  - the provider's id (`provider_number_id`);
  - `state`: `ordering` with its order, `active`, `failed` with the
    reason, or `releasing`;
  - the price shown when bought, and what the number can do.

  There is no foreign key, because numbers are synced to sites, which keep
  no provider accounts. `carrier` is the provider's name.
- **Search:** `GET /pstn/numbers/search` on an account the tenant may use
  (its own, or the platform's offered to it). It filters by country, kind,
  area code, contains and locality, and returns each candidate with its
  address requirement and price.
- **Buy:** `POST /pstn/numbers`, onto the account's connection, which must
  exist (409 without one):
  - at most 50 a request, none FCP has already;
  - on a platform account, only with `may_buy` and up to `max_numbers`
    (failed purchases do not count);
  - an address or bundle id already approved at the provider is passed
    through (Q5). Making a provider address from a location comes with
    P4's addresses.
  - Twilio buys at once: the number is `active` and `unassigned`.
  - Telnyx orders: the number is `ordering` and `reserved` until the order
    sweep (`fcp-admin`, every 30 s, under `fcp:pstn-orders`) sees the
    order deliver (`active`, `unassigned`) or fail. A Telnyx order
    succeeds or fails whole. A failed number is kept until it is
    dismissed with `DELETE`.
  - The audit row's detail (`audit::AuditDetail`, a response extension any
    handler may set) names each number, its state and the price shown.
- **Import:**
  - `GET …/accounts/{id}/numbers` lists what the account holds, each
    number marked `here`, `elsewhere` or `new`, whether it rings on the
    connection, and where it rings instead.
  - `POST …/numbers/import` attaches the chosen numbers to the connection
    and keeps them. A number ringing somewhere else is taken only with
    `confirm_moves`.
  - On the platform's routes each number names its `tenant_id`; a tenant
    imports only from its own accounts.
- **Release:** `POST /phone-numbers/{id}/release` on a provider's number
  needs `pstn_manage` and the number typed back as `confirm` (spaces and
  dashes allowed). The number is `releasing` while the provider is asked,
  then the row is deleted. A number on a line is refused, as before.
- **Detach:** `POST /phone-numbers/{id}/detach` forgets the number in FCP
  and leaves it at the provider.
- **Plain delete is refused** for a provider's number unless it failed.
- **An account is not removed** while FCP has numbers on it; numbers are
  checked before its connection.
- **Twilio's trunk** learns bought, imported and released numbers as caller
  IDs at once (`refresh_owned_numbers`).
- **Events** (`PlatformEvent::Pstn`):
  - `pstn.number_bought`, `pstn.number_failed` and `pstn.number_released`
    name the tenant;
  - `pstn.connection_drifted` is raised when a look finds different drift;
  - `pstn.account_failing` is raised when a check finds the credentials
    newly refused.

  `pstn.emergency_registration_failed` came with P4.
- **Proved by** `api_postgres/pstn.rs`:
  - `numbers_are_searched_for_and_bought_onto_the_connection`: Twilio at
    once, Telnyx ordered and swept, limits, events, audit;
  - `numbers_an_account_holds_are_imported_released_and_detached`.

**P4 — Emergency addresses and CNAM.**
- Registration on change and its status kept.
- The activation gate.
- Twilio's clear-then-set; Telnyx's `cnam_listing`.

**Done (v0.25.728).**
- **Where it is kept:** `provider.emergency` on the number (no migration):
  `registering`, `registered`, `unregistering`, `failed` with the
  provider's reason, the provider's address id, and the address it is for
  (`E911Address::registration_key`, folded so case and spacing are not an
  edit). The phone number response shows `provider.emergency`,
  `emergency_reason` and `cnam_listed`.
- **Registration on change:** `PATCH /phone-numbers/{id}` on a provider's
  number with a new or edited `e911_address` asks the provider
  (`fcp_api_core::pstn_emergency::on_change`) before the number is kept,
  under the tenant's name, the country as ISO alpha-2. The same address
  again asks nothing. An address the provider refuses (4xx) is kept as
  `failed` and the rest of the change stands; a provider that cannot be
  reached leaves it `registering` for the sweep.
- **The sweep:** the 30 s order sweep (`fcp:pstn-orders`) also runs
  `sweep_emergency`: every number `registering` or `unregistering` is asked
  about again. On Twilio a changed address is cleared first
  (`unregistering`); once the provider says the old one is gone, the sweep
  sets the number's current address. A number never set at the provider is
  asked for again the same way.
- **Final refusals:** a `failed` address is left alone until it is edited,
  and `pstn.emergency_registration_failed` names the tenant, account and
  number.
- **The activation gate (Q9):** `PhoneNumber::can_activate` refuses a
  provider's number until its emergency address is `registered`.
- **CNAM:** `PstnProvider::set_cnam`. A changed `cnam` on a Telnyx number
  is listed (`cnam_listing`) before the number is kept; a name Telnyx
  refuses fails the request and nothing changes. Twilio answers that it
  does not list names through its API (§6), and `cnam_listed` stays unset.
- **Proved by** `api_postgres/pstn.rs`
  `a_providers_number_has_its_emergency_address_registered_before_it_activates`:
  Twilio registered, activation held then allowed, the same address asking
  nothing, a move cleared then set; Telnyx's caller name listed and an
  invalid one refused, an address refused with the event and left alone.

**P5 — The admin UI.**
- The Providers page, and Phone Numbers' Buy, Import, Release and Detach.
- Emergency registration shown.
- Browser tests against an admin whose `[pstn.providers]` point at the
  stand-ins.

**Done (v0.25.729).**
- **Providers** (Advanced, beside SIP Trunks; `ProvidersPage.tsx`):
  - a platform administrator's *Platform accounts* and a tenant's *Your
    accounts* (a platform administrator sees the latter once a tenant is
    picked), with the platform's accounts offered to the tenant listed with
    their terms;
  - add and edit (provider, name, credentials never shown again, countries,
    TLS), check (the provider's answer and the connection's drift), delete;
  - the connection: Connect, Repair, Disconnect, drift on hover;
  - Tenants (platform accounts): offer with *may buy* and a limit, withdraw;
  - Numbers: what the account holds, each in FCP, elsewhere in FCP or not,
    and where it rings; import the chosen ones (into a tenant on the
    platform's), a number ringing elsewhere only once its move is ticked.
- **Phone Numbers:**
  - *Buy numbers* (`BuyNumbersDialog.tsx`) for the tenant in scope: an
    account it may buy on, area code, digits and kind, the provider's
    price, numbers needing an address at the provider not offered; bought
    at once or ordered;
  - a Provider column (ordering, not delivered, releasing);
  - the E911 column shows the provider's registration for a provider's
    number (registered, registering, changing, refused with its reason);
  - *Release to provider* with the number typed back, *Detach from FCP*,
    and Delete only where the API allows it.
- **The UI client** takes an empty 200 as no content (the pool release
  answers so).
- **Proved by** `e2e/providers.spec.ts`, against the stand-ins
  `crates/fcp-admin/tests/ui.rs` starts with `[pstn.providers]` pointing at
  them: a platform administrator connects and checks Twilio, offers it,
  imports its number into the default tenant; in the tenant buys a number
  at its price, releases it with the number typed back, detaches the
  imported one, and is refused removing the connection while the detached
  number is still on it; a tenant administrator adds, connects,
  disconnects and deletes a Telnyx account of its own.

**P6 — By hand on D8.** A real Twilio account and a real Telnyx account:
connect, buy one number each, call in and out over TLS and SRTP, register the
emergency address, call 933, then release. The findings are written down.

## 6. Not in this project

- **Porting.** The model is there, but the APIs differ in maturity (Twilio's
  is US-only beta, Telnyx's is GA). It is the natural next project once numbers
  have a provider.
- **Regulatory bundles and requirement groups made from FCP.** v1 takes an id
  already approved at the provider.
- **Twilio CNAM** through Trust Hub, and SHAKEN/STIR business profiles. These
  are a business's paperwork, done once in the console.
- **Telnyx dynamic E911** (per-call `Geolocation`). FCP already places devices
  (E911 block 2), and wiring that to Telnyx's endpoints is a follow-up.
- **SMS on numbers.** FCP has no messaging.
- **Twilio subaccounts per tenant** (Q2), managed Telnyx accounts, and
  providers' webhooks (Q10). Polling covers what v1 needs.
- **Charging tenants** for numbers, as recurring charges in billing. The price
  is shown, not billed (Q11).
- **A site's own provider account.**
- **Other providers** (Bandwidth, Vonage, SignalWire). The trait is shaped so
  that one is an implementation and a stand-in.

## 7. Questions

All eleven agreed on their recommendations (2026-12-02).

1. **Who may connect an account?** (a) The platform, offered to tenants as
   speech providers are, and each tenant its own; (b) the platform only;
   (c) tenants only. **Recommend (a).** An operator reselling numbers and a
   customer bringing an account they already have are both common.
2. **On the platform's Twilio account, one subaccount per tenant?** (a) No in
   v1: numbers on the main account, each tagged with its tenant in FCP and in
   the provider's friendly name or `customer_reference`; (b) a subaccount per
   tenant. **Recommend (a).** Subaccounts need a trunk each, closing one
   releases its numbers, and Telnyx has no equivalent without approval. It can
   follow as an option.
3. **How does FCP authenticate to the provider?** (a) Generated digest
   credentials, with the provider's ranges as FCP's inbound filter; (b) the
   provider allows FCP's IP addresses; (c) both. **Recommend (a).** FCP's
   egress address is often not known to the admin (NAT, several nodes), and
   Twilio enforces both when both are set. With Telnyx this is a credential
   connection, or an FQDN connection with credentials for outbound, so inbound
   does not depend on a registration.
4. **TLS and SRTP to providers?** (a) On whenever every edge URI is TLS, off
   otherwise, with a per-account override; (b) always required; (c) never.
   **Recommend (a).** Twilio's `Secure` refuses plain calls entirely, so an
   edge without a public certificate must be able to fall back.
5. **Numbers that need regulatory documents?** (a) v1 buys numbers that need
   nothing or an address, and takes a bundle or requirement group id already
   approved at the provider; (b) build document upload into FCP. **Recommend
   (a).** The rules change per country, and both providers say not to hardcode
   them.
6. **Where may a connection call?** (a) The countries the account allows, set
   on Telnyx's outbound voice profile from the account's settings (default US
   and CA), with FCP's classes of service still applying; (b) everywhere.
   **Recommend (a).** Toll fraud on a leaked credential is the classic loss,
   and the profile's daily spend limit is worth setting too.
7. **Who may buy?** (a) `pstn_manage` only, with a per-tenant `max_numbers` on
   a platform account and every purchase audited with its price;
   (b) anyone with number management. **Recommend (a).** Buying spends money
   the moment it is clicked.
8. **Twilio's owned-caller-ID rule?** (a) Send the forwarding user's own
   number, or else the tenant's main number, and put the original in
   `Diversion`; (b) let Twilio refuse; (c) offer verified caller IDs.
   **Recommend (a).** Forwarding to mobiles is find-me's whole point (D8 78),
   and refused forwards look like FCP's fault.
9. **Must a provider's number be registered for emergencies before it is
   Active?** (a) Yes, the registration's status gating `activate()`;
   (b) shown only. **Recommend (a).** Twilio charges for, and routes to a
   national centre, emergency calls from unregistered numbers, and FCP already
   gates activation on an address.
10. **Providers' webhooks or polling?** (a) Polling: 30 s while an order or
    registration is pending, hourly drift; (b) webhooks, which need a route the
    provider can reach and two signature schemes. **Recommend (a).** Nothing in
    v1 needs to be faster, and it works behind any proxy.
11. **Show or charge the monthly price?** (a) Show it at purchase and on the
    number, and keep it; (b) also charge tenants through billing as a recurring
    item. **Recommend (a)**, with (b) as a follow-up for operators who resell.
