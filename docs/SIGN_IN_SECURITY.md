# Sign-in security

Designed 2026-11-28 and agreed the same day on every recommendation (§ Questions), for D8 finding 74. Agreed before writing: the limits live
in FCP and are changed from the admin, reaching every node without a restart;
one page covers blocked SIP sources (with their history, the usernames tried,
unblock and an allow/deny list) and locked web accounts.

## 1. What there is

**SIP: blocking a source that keeps failing digest auth** (`fcp_sip::auth_block`,
installed by the call manager, the standalone registrar and the presence server;
the SBC only refuses what is blocked, since it authenticates no one):

- `max_auth_failures_per_source` (20) failures inside a fixed 60 s window block
  the source for `auth_block_secs` (900, at most a day). Each binary reads both
  from its own TOML (`[sip]`, the SBC's `[security]`) once, at startup.
- A failure is counted in one place, `Ha1Authenticator::refused`
  (`fcp-sip/src/auth.rs`): another realm, no such user, a wrong digest — on
  REGISTER, INVITE and SUBSCRIBE/PUBLISH, and only while our nonce is live. The
  username and realm are parsed there but not passed on: `on_failure` takes only
  the address.
- What a process keeps is in memory and keyed by address: the window's count and
  each block's end. No first failure, no usernames, no history. A restart forgets
  every block, and so does `install()` (the only way to change the limits).
- Each node blocks alone. A source blocked by one call manager may go on trying
  another, or the registrar.
- Siphon's transport asks FCP's predicate for every packet, frame and accepted
  connection, before TLS (`sip_transport::set_ingress_block`, v2026.11.25). The
  predicate may change at any time.
- Exempt from blocking and from the per-source rate limit: `[sip]
  trusted_sources`, `[e911] trusted_edges`, trunks' addresses, cluster members,
  the SBC's bound sites (`fcp_sip::ingress::Exemptions`). Nothing can be allowed
  or denied by hand.
- Seen only as `warn!`/`info!` log lines (so on the Logs page) and on the call
  manager's and presence server's `/status` (`auth_block`: blocked now with
  seconds left, totals) and `/metrics`. The registrar and SBC show nothing; the
  admin gathers nothing; no event is published.

**Web and API: locking an account that keeps failing**
(`fcp_api_core::SecurityPolicy`): 5 failures lock the account for 1800 s
(`account_status = locked`, `account_locked_until`), from fcp-admin's
`[security]`, set once at startup. A wrong TOTP code counts; app sign-in goes
through the same path. `user.sign_in_failed` (username, tenant, reason, source
address) is published and audited. `POST /users/{username}/unlock` exists; no
page lists who is locked.

## 2. The model

**Settings in the database, one row for the platform** (`sign_in_security`):

| Setting | Default | |
|---|---|---|
| `sip.enabled` | on | |
| `sip.max_failures` | 20 | per source per window |
| `sip.window_secs` | 60 | now a setting, 10–3600 |
| `sip.block_secs` | 900 | 60–86 400 |
| `sip.cluster_wide` | on | a block anywhere is a block everywhere (Q1) |
| `sip.repeat_window_secs` | 86 400 | how long a source's blocks are remembered, 1 h–7 days (§2.1) |
| `sip.escalate` | on | each repeat within the window doubles the block, up to a day |
| `sip.deny_after_blocks` | 3 | blocks within the window that earn a deny rule; 0 never, else 2–100 |
| `sip.deny_secs` | 604 800 | how long that rule lasts, 1 h–90 days |
| `sip.max_unanswered` | 30 | challenges a source never answers that block it; 0 off (§2.2) |
| `sip.unanswered_window_secs` | 600 | counted over, 1–60 min |
| `web.max_failed_attempts` | 5 | |
| `web.lockout_secs` | 1800 | |

A TOML value is the seed when the row does not exist yet, as `config_settings`
does; after that the row wins and the TOML keys are read by nothing but the seed.

**How a node learns of a change: Redis, on the beacon's tick.** Every binary that
blocks already runs a `ServiceBeacon` with a Redis connection and polls
`logs:level:<id>` every 5 s for the Logs page. It polls one more key,
`auth_block:config` (the settings and a version, written by the admin on every
change), and applies a new version with `AuthBlock::configure` — which, unlike
`install`, keeps the blocks and counts it has. A change reaches every node within
5 s. Without Redis, the TOML values stand.

**Blocks shared through Redis** (`sip.cluster_wide`):

- A node that blocks a source writes `auth_block:blocked:<addr>` with the block's
  end as its TTL, and a record of the block (`node`, `failures`, `usernames`,
  `realm`, `at`) onto the stream `auth_block:events` (capped).
- On each tick, every node reads the set of blocked addresses (a sorted set by
  end time, `auth_block:blocked`) and refuses those too.
- So a block reaches every node within 5 s. A restart keeps them: the node reads
  the set on its first tick.

**What is kept per failure window:** the count, when it began, and the last
distinct usernames tried (up to 10, at most 64 characters each). The username
reaches `note_failure` through `refused(source, nonce, username, realm)`. A
password is never kept or logged.

**Unblock, allow and deny** (platform administrators):

- **Unblock** removes the address from the set and publishes `auth_block:unblock`.
  Each node drops it from its own map on the next tick, and its count starts
  again from nothing.
- **Allow and deny rules** (`sip_source_rules`: an address or CIDR, `allow` or
  `deny`, a note, who, when, an optional expiry) are written to the Redis key
  `auth_block:rules` with a version.
  - An allowed address is exempt, like `trusted_sources`. It is never blocked and
    never rate-limited, so it suits an office's NAT address.
  - A denied address is refused at the transport, always, and never counted.
  - An expired rule stops applying, and is swept.

**History in Postgres, written by the admin.** The admin reads `auth_block:events`
(a consumer group, so one admin of several writes each block once) into
`sip_auth_blocks`:

| Column | |
|---|---|
| `id`, `source` (inet) | |
| `node_id`, `site_id` | |
| `blocked_at`, `until` | |
| `failures`, `usernames`, `realm` | |
| `unblocked_at`, `unblocked_by` | when someone lifted it early |

The admin also publishes `system.sip_source_blocked`, so a webhook or the
notification channels can tell someone. Rows are kept for 90 days (Q2), swept by
the admin's existing retention task.

**Web lockout live:** the admin reads `web.*` from the settings row through a
10 s cache, in place of the startup `SecurityPolicy`. The page lists accounts
locked now, and the recent failed sign-ins from the audit's `user.sign_in_failed`
rows (who, from where, why). Unlock is the existing route.

A username that names no account is counted and locked the same way (v0.25.707):
`web.max_failed_attempts` wrong tries lock it for `web.lockout_secs`, answered
as a locked account is, so the answers never tell which names exist. Its count
is kept in the admin's memory (`fcp_api_core::v1::unknown_accounts`), per
tenant hint and lower-cased name, and is not listed among locked accounts. A
new password, set by an administrator or by the user, starts the account's count
again and lifts a lock (v0.25.706).

**Sites.** A site's nodes block with the cloud's settings: the row is journaled
and synced, so the site's admin writes the same Redis key on the site's own Redis.
A site's blocks stay at the site. Its admin records them in the site's
`sip_auth_blocks`, and the link ships them up as it ships CDRs, so the cloud shows
them with `site_id`. Rules are synced down too. A site cannot change either; its
admin's page shows them read-only, as other synced resources are.

### 2.1 Sources that come back (v0.25.700)

D8's first day with the page showed why a fixed block is not enough: a
scanner came back within a minute of every block's end, 20 more guesses each
time, all day. Each block is now longer than the last, and a source that keeps
coming back is denied.

- **Escalation, at the node.** Each node remembers, per source, the blocks it
  made and the shared blocks it heard of through `auth_block:blocked`, for
  `repeat_window_secs`. A block of a source with `n` earlier blocks in the window
  lasts `block_secs × 2ⁿ`, never more than a day (`SipBlockSettings::block_secs_for`):
  900 s, then 30 min, 1 h, 2 h … A shared block is counted once by its end
  time, so hearing it on every tick, or a node's own block coming back from the
  set, is not a second one. A node that restarts starts its count again; the
  deny below does not depend on it.
- **`repeat` on every block:** the earlier blocks the node counted, kept in
  `sip_auth_blocks.repeat` (migration 172), shipped up from sites, and shown on
  the page, the API's `BlockView` and `system.sip_source_blocked`.
- **The deny, at the admin.** As the admin records a block it counts the
  source's blocks in the history within the window, newest first, stopping at
  one lifted by hand (`fcp_api_core::v1::sign_in_security::deny_if_repeated`).
  At `deny_after_blocks` it writes a deny rule for the address alone, expiring
  after `deny_secs`, made by `sign-in security`, with a note naming the count and
  the usernames tried. It hands the rules to every node and says
  `system.sip_source_denied` (source, rule, blocks, when it ends, the site).
  Nothing is made when a rule already names the source: denied already, or
  allowed by someone who meant it. Blocks a site ships up are counted the same
  way, and the rule reaches the site with the rest. A site's own admin never
  makes one (its rules are the cloud's).
- **Lifting a block by hand** forgets the source's count on every node, and
  the deny's count stops at it, so a source someone trusted starts again.
- **A rule from any block.** Each row in Blocked now and History has
  **Create rule**, which fills the rule form with the source, `deny` and a note
  naming the node and usernames, to be widened to a network or changed to allow
  before it is added. A row whose source a rule names shows **Denied** or
  **Allowed** instead (`BlockView.rule`).

### 2.2 Sources that never answer (v0.25.701)

Only wrong credentials on a nonce this node issued were counted, so a scanner
that sends INVITEs with no credentials, and never answers the 401, was never
blocked: on D8 one address sent 828 in three hours, about five a minute, each
challenged and dropped.

- **What counts as unanswered:** a request challenged because it proves
  nothing, either no credentials at all (an INVITE through
  `Ha1Authenticator::authenticate_at`, a REGISTER or SUBSCRIBE through
  `note_challenged`) or wrong ones on a nonce this node never issued.
- **What clears it:** any sign-in from the address. A phone's first REGISTER or
  INVITE is always challenged and answered within a second, so its count never
  builds; an office behind one NAT address signs in all day. A sign-in also
  makes the address shared for a day, where failures are counted by name
  (§2.6).
- **The block:** `max_unanswered` (30) within `unanswered_window_secs` (10
  minutes) blocks the source the same way failures do: escalated, shared,
  recorded and denied after repeats. It is recorded with `reason = unanswered`
  (`sip_auth_blocks.reason`, migration 172), and the usernames are the From
  users it gave. The page shows the count as "unanswered".
- **The trade-off, agreed 2026-11-29:** unlike a wrong answer to our nonce, an
  unanswered challenge proves nothing about who sent it. Someone forging UDP
  packets from an office's address could get that office blocked. An allow
  rule for the address prevents it, and TCP and TLS cannot be forged.
- Sources exempt from the per-source rate (trunks, trusted edges, other nodes)
  are never counted, as for failures.

### 2.3 Addresses no trunk names (v0.25.704)

A node that admits INVITEs by source address (the SBC; a call manager with
`auth_invites` off) answers 403 to an address that no enabled trunk names, and
nothing counted it, so a scanner probing only the SBC was never blocked. On D8,
179.43.130.18 sent one INVITE every three minutes to the SBC and the call
manager alike.

- **What counts:** each 403 "no trunk configured for source"
  (`fcp_sip::auth_block::note_no_trunk`), in its own count against
  `max_unanswered` within `unanswered_window_secs`. A block is recorded with
  `reason = no_trunk` (migration 173); the page shows the count as "not a
  trunk", and the usernames are the From users given (v0.25.705).
- **Usernames tried (v0.25.705):** the user part of the From URI without a
  `:password` (RFC 3261 §19.1.1): a scanner sending
  `sip:0011341692157:5060@…` tried `0011341692157`.
- **Escalated, never denied (agreed 2026-11-30):** a carrier whose address is
  missing from its trunk, or that moved, looks like a probe. Its blocks double
  as any other's, up to a day, but `deny_if_repeated` never makes a rule from
  one, and `no_trunk` blocks do not count toward another reason's deny.
- **Fixing the trunk lifts the block:** creating or updating an enabled trunk
  lifts any block on the addresses its hosts name (literal addresses, and names
  as they resolve then), as an unblock by hand does, so its strikes start over.
  Whoever may edit a trunk may thereby unblock its addresses; they could admit
  them by naming them anyway.

### 2.4 Web sign-in by address, and every lockout kept (v0.25.708)

- **The address.** The admin serves with the connection's peer address. The
  client's address is the peer, unless the peer is on a loopback or private
  address (the stack's own proxy), whose `X-Real-IP` is taken: the proxy sets it
  from its own peer. A client's `X-Forwarded-For` is never believed; the request
  carries the address worked out in both headers, so the audit log is right too
  (`fcp_api_core::audit::client_address`).
- **An address failing too often** is refused web sign-in: `web.max_failed_per_source`
  failures (default 20; 0 turns it off) within `web.source_window_secs` (900),
  whatever names they tried, refuse the address for `web.source_block_secs`
  (1800) with `403 Too many failed sign-ins from this address`. One address
  trying many names, each below an account's limit, is stopped this way. Counted
  in the admin's memory (`fcp_api_core::v1::sign_in_sources`), on sign-in, a
  second factor and changing an expired password. `GET /web-sources` lists the
  addresses refused now and `DELETE /web-sources/{addr}` lets one in.
- **Where a locked account's failures came from:** each name keeps the addresses
  its failures came from (up to ten), shown with the account on the Locked
  accounts card; a sign-in or an unlock starts them again.
- **Every lockout kept** (`sign_in_lockouts`, migration 174, 90 days): an
  account, a name with no account, or an address, with the addresses, the names
  an address tried, the attempts, when and until, and who lifted it early.
  `GET /lockouts?kind=&subject=` pages them (a name in any case, or an address
  among their addresses), `GET /lockouts/summary` takes them together by what
  was locked (times locked, last, every address and name), and `GET
  /lockouts/export` and `GET /history/export` save them as CSV or JSON Lines
  (`format=`). Both lists give their `total`.

### 2.5 Access rules (v0.25.771)

A rule may name a service (`sbc`, `call-manager`): it is then an **access
rule** for that service's SIP port, what `[core.security] signaling_acl` and
`[security] acl` held before they moved here
(`docs/CONFIGURATION_IN_DATABASE.md` C9d2). The most specific access rule
matching an address decides (a deny before an allow of the same network),
and an address none matches is answered. An access rule's allow only
admits: it never exempts from blocking, and access rules never reach the
nodes' sign-in checks, an automatic deny's check, or a site from its cloud
(a site keeps its own). The page shows them under Access rules, a card per
service.

### 2.6 Shared addresses: the name held, not the address (v0.25.917)

On D8 on 2026-12-30 a desk phone at home kept alice's old password after it
was changed for the app. Its REGISTERs, each challenged and never answered with
the right password, blocked the home address three times in a day (10
unanswered within an hour, as D8 is set), and the third block made a week's
deny rule. Bob's app at the same address signed in every hour, and each
sign-in cleared the count (§2.2), but the phone filled it again in between. So
everyone at home was cut off, the app's TLS connections reset at accept,
because of one name.

- **A shared address:** one that some account proved its password from within
  the last day (`SHARED_ADDRESS_SECS`). This node remembers it in memory
  (`fcp_sip::auth_block`).
- **Counted by name there:** wrong credentials and unanswered challenges from a
  shared address count per name, against the same limits and windows as an
  address (`max_failures` in `window_secs`, `max_unanswered` in
  `unanswered_window_secs`). A sign-in by a name clears that name's count.
- **The hold:** a name that reaches the limit is held at that address for
  `block_secs`, doubled for each earlier hold of that name there within
  `repeat_window_secs` when escalating. While held, that name's requests from
  that address are refused without their credentials being read, even the
  right password (it could otherwise be guessed there), and are not counted.
  Every other name at the address, and the held name anywhere else, carries on.
  It is logged as "Holding a name at a shared address", shown on the node's
  `/status` (`auth_block.held_names`, `holds_total`) and in
  `fcp_sip_auth_held_names` and `fcp_sip_auth_holds_total`. An unblock of the
  address by hand lifts its holds.
- **Never the address:** a hold is no block. It is not recorded in the
  history, shared with other nodes, or counted toward escalation or a deny
  rule.
- **A scanner is still blocked:** when `MAX_NAMES_AT_SHARED_ADDRESS` (5)
  distinct names fail at a shared address within the window, it is blocked as
  any address is: escalated, shared, recorded and denied after repeats. One
  stolen password does not buy a scanner per-name counting for every name it
  tries.
- **Not by name:** an INVITE no trunk names (§2.3) and a request that names no
  user still count against the address.
- **Left as they are:** holds are per node and in memory, so a call manager
  that restarts forgets them, and a held name may try once more on each node of
  a cluster. They are not on the page or in the history. The fixed phone of the
  story waits out its hold (15 minutes at first) before it signs in.

## 3. The API

Under `/api/v1/system/sign-in-security`, platform administrators only (Q3):

| Route | |
|---|---|
| `GET`, `PUT /` | the settings |
| `GET /blocked` | blocked now, cluster-wide, with node, failures, usernames, seconds left |
| `DELETE /blocked/{addr}` | unblock |
| `GET /history?source=&since=&limit=&cursor=` | past blocks, paged |
| `GET`, `POST /rules`; `PUT`, `DELETE /rules/{id}` | allow and deny |
| `GET /history/export?source=&format=` | every block, CSV or JSON Lines |
| `GET /locked-accounts` | across tenants, with the addresses the failures came from |
| `GET /lockouts?kind=&subject=&limit=&cursor=`, `/lockouts/summary`, `/lockouts/export` | web sign-in lockouts (§2.4) |
| `GET /web-sources`; `DELETE /web-sources/{addr}` | addresses refused web sign-in (§2.4) |
| `GET /failed-sign-ins` | recent, from the audit |

A tenant administrator sees their own tenant's locked accounts and failed sign-ins
on the Users page: a Locked filter and a Sign-in activity tab, both from routes
that already exist or are filtered by tenant.

## 4. The page

**System › Sign-in security**, with three tabs:

- **SIP.** The settings. Blocked now (address, nodes, failures, usernames tried,
  time left, Unblock). History, searchable by address. Rules (allow/deny, CIDR,
  note, expiry).
- **Web sign-in.** The two settings. Locked accounts (user, tenant, until,
  Unlock). Recent failed sign-ins.
- **Metrics.** `fcp_sip_auth_blocks_total` and `fcp_sip_auth_dropped_total`
  summed across nodes, which the nodes already export.

## 5. Phases

- **S1, the node.**
  - `AuthBlock::configure` (limits changed live, blocks kept) and the window as a
    setting.
  - Usernames and realm into `note_failure`.
  - The Redis keys `auth_block:{config,blocked,rules,events}` read on the beacon's
    tick, and allow/deny in the predicate.
  - The registrar and SBC exposing `auth_block` on `/status`.
  - Proved by a two-node test: one node's block refuses the source at the other,
    and survives a restart.
- **S2, the admin.**
  - The `sign_in_security` row (seeded from TOML), `sip_source_rules` and
    `sip_auth_blocks` (migration).
  - The routes, the consumer recording blocks, `system.sip_source_blocked`, and
    web lockout read live.
- **S3, the page,** with a browser test.
- **S4, sites.** The settings and rules journaled down, blocks shipped up.

## 6. Questions

1. **Cluster-wide blocks:** a block on any node applies to every node
   (recommended); or each node blocks alone, as today.
2. **History kept:** 90 days (recommended); a setting; or as long as the audit
   log.
3. **Who sees SIP blocks:** platform administrators only, since an address isn't a
   tenant's (recommended). Tenant administrators see their own users' locked
   accounts and failed sign-ins.
4. **Rules' expiry:** optional per rule (recommended); always permanent; or always
   expiring.
5. **Telling someone:** `system.sip_source_blocked` as an event, so webhooks and
   notification channels can carry it (recommended); or the page alone.
