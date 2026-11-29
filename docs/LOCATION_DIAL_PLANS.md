# Dial plans per location

Designed 2026-11-28 and agreed the same day on every recommendation (§ Questions), for D8 finding 76: an enterprise with many sites, each with
its own operator on 0 and its own extension length, which affects only that site's
people. Agreed before writing:

- A "site" here is a **location**. A hybrid site serves one or more locations and
  behaves the same.
- **Numbering is the tenant administrator's choice**:
  - either every extension stays unique across the tenant;
  - or extensions are unique within a location, may repeat across locations, and
    another location is reached by a site code.

## 1. What there is

- **Every number is the tenant's.**
  - `extensions` is `UNIQUE(tenant_id, number)`.
  - Every lookup is (tenant, number). There are about forty callers:
    - `get_extension_by_number` and `ring_plan::user_of`;
    - the forwards, find-me, hoteling, line keys and `X-FCP-Line`;
    - `*98`, queues and agent login, MWI, BLF/presence, the directory;
    - provisioning labels, the flow `Dial` node, transfers.
- **An extension already has an optional `location_id`** (migration 022). It is
  used only to place a caller (`caller_location`: the device's location, else the
  extension's, else a line's number's).
- **Locations already have their own routing rules** (`routing_rules.location_id`,
  `docs/TENANT_SCOPE.md` §3.6), tried before the tenant's for that location's
  callers. But a rule decides deny or a trunk: it cannot point "0" at a person or
  a queue.
- **"0" goes nowhere.** An extension may not start with 0
  (`validate_extension_number`), and a dialed 0 falls through to the registrar
  and the trunks.
- **The dialed string's shape is the node's** (`[pbx] max_extension_digits`, 6):
  up to that many digits is internal, 10–11 digits is North American E.164. It is
  not per tenant or location.
- **Two bugs found writing this:**
  - `POST /extensions` with a number that already exists silently replaces it:
    `put_extension` upserts `ON CONFLICT (tenant_id, number)`, and the API checks
    nothing. Parking lots have a dial-plan clash check; extensions don't.
  - The node's PBX hunt groups are keyed by number with no tenant.
- **Hybrid sites** receive the whole tenant's extensions and locations, not a
  slice. An extension at another site isn't sent down a link: only E.164 numbers
  are (`route_to_site`).

## 2. The model

**The tenant's numbering mode** (`tenants.dial_plan.numbering`):

| Mode | Extensions are unique… | Reached from another location by |
|---|---|---|
| `tenant` (default, today's) | across the tenant | the extension alone |
| `location` | within a location | site code + extension |

Changing the mode:
- `tenant` → `location` is always allowed: nothing clashes.
- `location` → `tenant` is refused while any number repeats, and the clashes are
  listed.

**A location's dial plan** (new fields on `locations`):

| Field | |
|---|---|
| `extension_length` | 2–6. New extensions here must have it; dialed strings of this length are looked up here first. |
| `operator` | A target, as forwards are (a user, an extension, a queue, a flow, a hunt group, a number); 0 rings it for this location's callers. |
| `site_code` | Digits unique in the tenant; required in `location` mode. |
| `outside_prefix` | Optional, e.g. 9. Stripped before an outside call is routed. |
| `local_numbers` | Optional patterns treated as internal here, for short codes the location has. |

**The tenant's dial plan** (`tenants.dial_plan`):

| Field | |
|---|---|
| `numbering` | as above |
| `site_prefix` | e.g. 8, the digit that starts "another site" in `location` mode |
| `operator` | the tenant's own, for a caller with no location, or a location without one |
| `default_extension_length` | used where a location doesn't set one |

**How a dialed string is resolved, for a caller at location L.** This replaces
the extension step of `forward_invite_to_b_leg`. Emergency numbers, feature codes,
parking and the rest keep their order before it.

1. **`0` alone** is L's operator, else the tenant's. Each rings as its target
   does (a queue queues, a flow runs). With neither, it falls through as today.
2. **`site_prefix` + a site code + an extension** (`location` mode) is that
   location's extension.
   - Site codes are matched longest-first, and must be prefix-free (checked when
     saved), so `8` `23` `101` is unambiguous.
3. **An extension at L.** In `location` mode, (L, number). In `tenant` mode,
   (tenant, number), as today.
4. **Otherwise, a tenant-wide extension.**
   - In `tenant` mode, any extension.
   - In `location` mode, an extension with no location, the tenant's own (e.g. a
     main queue at 500): unique across the tenant and dialable from anywhere.
5. **`outside_prefix`**, when L has one, is stripped, and what follows goes to
   routing and the trunks, as a number does today.

A caller with no location (an app outside every network, a device placed
nowhere) skips 1's location operator, 2 still works, and 3 has no L. In `location`
mode they reach other locations by site code.

**Identity follows the extension.** In `location` mode an extension's full
identity is (location, number). Where FCP shows or carries an extension, it carries
the location too:

- the caller ID an internal call shows, as "101 (Head office)", or with the site
  code;
- `X-FCP-Line` (`extension:<location>:<number>`);
- the directory, BLF keys, forwards and find-me targets (a target string like
  `extension:101@HQ` or `8 23 101`, stored resolved to the extension's id);
- the queue agent logged in by extension;
- `*98` (your own location's mailbox).

Everything that today looks up (tenant, number) gains a location, or takes the
caller's. This is the bulk of the work, in phases L2–L3.

**Checks when anything is saved:**
- An extension's number has its location's length.
- It doesn't clash in its scope (tenant or location) with another extension, a
  parking lot or slot, a queue's number, a meeting room, a site code, the site
  prefix, 0, or a feature code. That is the parking lots' check, made shared.
- `POST /extensions` refuses a clash (409) instead of replacing.

**Hybrid sites.**
- A site's admin receives the tenant's dial plan and its locations' plans by sync,
  as now.
- Its call manager resolves exactly as the cloud's.
- A site-code call to a location served by another site goes up the link to the
  cloud and down to that site. That is the E.164 path (`route_to_site`) widened to
  "an extension whose location is served by a site": the location gains
  `served_by` (built as `cloud`, a site, or unset for wherever the call is).
- A site with no link resolves what it holds. Another site's people are
  unreachable until the link is back, which is what survivability already means.

## 3. The API and page

- `PUT /tenants/{id}/dial-plan` and `GET` (a tenant administrator, the tenant's
  own).
- Locations' plan fields on `/locations`.
- `GET /dial-plan/preview?from_location=&dial=` shows what a string reaches and
  why, alongside the routing preview that exists.
- `/extensions` takes and returns `location_id` and refuses a clash.
- **Settings › Dial plan** (a tenant page): the mode, the site prefix, the
  tenant's operator and default length. A table of locations: length, site code,
  operator, outside prefix. A **Try a number** box that runs the preview.
- The Locations page's form gains the same fields. The Extensions page groups by
  location in `location` mode and shows each number with its site code.

## 4. Phases

- **L0, the bugs (now).**
  - `POST /extensions` refuses an existing number (409) instead of replacing it.
  - Extensions, lots, queues and meeting rooms share one clash check.
  - The node's hunt groups are keyed by tenant.
- **L1, operators and lengths (both modes).**
  - The plan fields; 0 to the location's or tenant's operator.
  - Extension length enforced per location; `outside_prefix`.
  - The preview, and the Dial plan page in `tenant` mode.
  - That alone answers "each site's 0 and its own length" where numbers stay
    unique.
- **L2, `location` numbering, the model and calls.**
  - `UNIQUE(tenant_id, location_id, number)` with a partial unique index for
    tenant-wide extensions.
  - The resolution above; site codes and the prefix; identity on caller ID and
    `X-FCP-Line`; the mode switch and its clash list.
- **L3, `location` numbering, everything else.**
  - Every (tenant, number) lookup in section 1's list taking a location: forwards,
    find-me, transfers and Replaces, BLF and the directory, queues, `*98`, MWI,
    hoteling, provisioning line keys, the flow `Dial` node, Anvil's `/me` views
    (the directory showing site codes).
- **L4, sites.**
  - `served_by`; extension calls across sites through the cloud;
    survivability tested with the link cut.
- **A1 (Anvil).** The app's dialer and directory showing site codes; nothing else
  changes, as it dials strings.

## 4a. As built

- **L0 (v0.25.685).** `POST /extensions` refuses a taken number (409);
  extensions, parking lots, queues and meeting rooms share one clash check
  (`fcp_api_core::v1::numbers`); the node's hunt groups carry `tenant`.
- **L1 (v0.25.695).** `fcp_core::dial_plan` (the tenant's and each
  location's plan, migration 169), 0 to the location's operator else the
  tenant's, lengths, outside prefixes, `/dial-plan`,
  `/locations/{id}/dial-plan`, `/dial-plan/preview`, the Dial Plan page.
- **L2 (v0.25.696).** Numbering by location: extensions unique per
  (tenant, location) (migration 170), site codes behind the site prefix,
  another location's number alone refused (404), a caller from elsewhere
  shown as "Name (Location)", the mode switch and its clash list. A put of
  a number already stored writes over it, as before.
- **L3 (v0.25.697).** Every lookup through `fcp_sip::numbering`, read
  from a location: forwards and find-me from the owner's, REFER and API
  transfers from the referrer's, the flow `Dial` node from the caller's,
  hoteling from the host device's; a device's extension line keyed
  `extension:<location>:<number>` and registered by its site code form;
  presence, BLF and speed-dial keys and queue agent names in the site code
  form; a user's own extension at their location;
  `/extensions/{number}?location_id`; `dial` and `location` on
  `/me/directory`.
- **L4 (v0.25.698).** A location's plan says whose stack serves it
  (`served_by`: `cloud` or one of the tenant's sites; unset, wherever the
  call is, as before). Dial plans are journaled
  (migration 171) and synced: a site resolves as the cloud does, and its
  admin refuses `dial-plan` (a location's is under `locations`). A call
  for an extension is rung where its location is served
  (`SipMessageHandler::extension_to_site`):
  - at a site, one it does not serve goes up its link
    (`InboundTrunks::link_to_cloud`), as the string no other location
    shares (the site code form);
  - at the cloud's edge (the SBC, `InboundTrunks::is_cloud_edge`), one a
    site serves goes down that site's link, and one the cloud serves to
    the call manager behind it; the edge applies no dial plan of its own;
  - at a call manager of the cloud's, a number or extension a site serves
    goes to the edge, `[b2bua] cloud_edge_uri`, naming its tenant and
    caller (`X-FCP-Caller-Tenant`/`-User`), which the edge believes from
    its `[core.e911] trusted_edges`; unset, it is rung there and nothing
    answers.
  Proved by `fcp-link/tests/extensions.rs`: two sites and the cloud; site
  A to the branch's extension at site B, site B to head office, head
  office to site A, audio both ways; with site B's call manager gone its
  extensions answer 480. The Dial Plan page has "Served by".
- **A1 (Anvil v0.2.111, anvil #119).** The directory and transfer picker
  show another location's people by the number `/me/directory` says to
  dial (the site code form) with their location; the keypad suggests and
  matches it; with no dial string a location's person is dialed by name.
  All phases done.

## 5. Questions

1. **0 when no operator is set:** falls through as today (recommended); or refused
   with a "no operator" announcement.
2. **The tenant's own extensions in `location` mode** (a main queue at 500
   reachable from every location): allowed, unique across the tenant and checked
   against every location (recommended); or every extension must belong to a
   location.
3. **Caller ID across locations in `location` mode:** the extension with its
   location's name, "101 (Head office)" (recommended); or with its site code,
   "8 23 101", which can be redialled as it is.
4. **The node's `max_extension_digits`:** kept as the outer limit, with each
   location's length within it (recommended); or replaced by the locations'
   lengths entirely.
5. **Order of work:** L0 at once, then L1, which alone covers the finding for
   tenants that keep numbers unique, then L2–L4 (recommended); or L2 before L1.
