# SNMP

Designed 2026-12-15 and agreed the same day on every recommendation (§6).
Asked for: SNMP set up so every node, every service in the cluster, and the
system as a whole send traps for monitoring, with just about everything a
trap. The OIDs sit under Feryx's IANA Private Enterprise Number, 68132,
assigned 2026-12-18; until then they used 32473, which RFC 5612 reserves for
documentation and examples (§6 Q1).

## 1. What there is

- **No SNMP anywhere.** No crate, setting, document or dependency mentions it.
  Operators watch FCP through `/metrics` (Prometheus), the admin's pages,
  tenant webhooks and the log viewer. An operator whose network operations
  centre runs an SNMP manager (Zabbix, LibreNMS, SolarWinds, PRTG, Nagios with
  snmptrapd, an OSS) sees nothing.
- **Events are the richest source.** `PlatformEvent::EVENT_TYPES` lists 183
  types in 25 families:

  | Family | Types | Kind |
  |---|---|---|
  | `system` | 25 | the platform's own: started/stopping, nodes joined/left/draining, cluster partition, version skew, site link, services up/down, backups, storage, KEK, SIP sources blocked/denied, settings and restarts |
  | `trunk`, `pstn`, `emergency`, `email`, `speech`, `device` | 15 | operational: trunk registration and health, provider accounts and numbers, emergency notification failed, mail failed, speech caps, firmware and push |
  | `call`, `media`, `registration`, `presence`, `line`, `sip` | 37 | per call and per phone, at call rate |
  | `conference`, `queue`, `ivr`, `flow`, `recording`, `voicemail`, `hoteling` | 83 | per room, caller, flow, message |
  | `user`, `billing`, `cdr`, `compliance` | 23 | business and audit |

  Some are alarms already, even though nothing calls them that. They come in
  pairs that raise and clear: `kek_unreachable`/`kek_recovered`,
  `storage_low`/`storage_recovered`, `service_down`/`service_up`,
  `restart_pending`/`restart_completed`. Others are thresholds:
  `queue.service_level_warning`, `billing.balance_low`,
  `media.quality_warning`, `call.quality_poor`, `speech.cap_near`.
- **How events travel.** Four binaries write to the Redis event bus directly:
  the call manager, events server, jobs and link. Pub/Sub carries the
  real-time fan-out and a stream (`event_stream`, 10,000 entries) makes it
  durable. The conference, IVR and voicemail servers, the admin and the backup
  service post theirs to the events server's `/ingest`. The events server
  already reads the stream through a consumer group, which is how a tenant's
  webhook fires once per region however many events servers run.
- **Seven services publish no events at all.** The SBC, registrar, media
  server, presence server, WebRTC gateway, TTS server and API gateway are
  silent on the bus.
- **Every binary has a beacon.** All fifteen binaries plus the link write a
  `ServiceRecord` to `fcp:service:<id>` every 5 s (`docs/SERVICES.md`). It
  carries:
  - the service's state;
  - its checks (database, Redis, dependencies; each required or not, ok,
    error, since);
  - a `load` map (only `calls`, `jobs_queued` and `jobs_failed` today);
  - its disks and its settings status.

  The admin reconciles beacons under one lock (`fcp:services:sweep`), keeps
  them in `service_instances`, and raises `system.service_up`/`_down`, the
  KEK, storage and restart events from them. So the admin is already the
  cluster's watchdog: a node that dies says nothing, and the admin notices.
- **Gaps that "everything a trap" exposes:**
  - **A failing check is a metric only.** `fcp_service_check_failing` exists,
    but there is no event when the database check of a node turns red.
  - **Beacons carry no process resources.** CPU, memory, file descriptors and
    threads aren't reported.
  - **No certificate expiry warning.** TLS identities reload with their files
    (L4), but nothing warns before a certificate lapses. The SBC's
    STIR/SHAKEN certificate isn't covered either.
  - **Pipeline backlogs aren't alarmed.** The CDR stream's pending entries,
    the jobs queue and a replica's lag have no alarm.
  - **The central path can't report its own failure.** An events server that
    is down can't tell anyone, and nor can a node that has lost Redis.
- **Settings and sites already have homes.**
  - Configuration goes in the settings store (`fcp-settings`, the catalog,
    live where it can be, a last-known-good file per node).
  - Content with secrets goes in its own table, sealed at rest.
  - A site's services and events already come up its link
    (`SiteHeartbeat.services`, `origin_site`).
- **Libraries.**
  - `snmp2` 0.5.3 (MIT/Apache) encodes v1/v2c/v3 PDUs, including Trap and
    InformRequest. It has USM with MD5/SHA-1/SHA-2 authentication and
    DES/AES-128/192/256 privacy, on RustCrypto or OpenSSL. Its session type is
    a manager's: it does get, getnext, getbulk and set, but has no trap
    sender and no agent. Sending a trap means building the PDU with
    `to_bytes_with_security` and our own engine ID, boots and time, then
    sending it ourselves.
  - `rasn-snmp` 0.30 has the ASN.1 types for v1, v2c and v3 messages, and
    nothing above them.
  - N0 found `snmp2` cannot send a trap from outside its crate: its PDU's
    `version` is crate-private with no constructor, its buffer and `build`
    are crate-private, and its v3 builder always sets the reportable flag a
    trap must not carry. `fcp-snmp` is therefore written on `rasn-snmp`'s
    types, with USM on RustCrypto's HMAC, SHA-1/SHA-2 and AES-CFB (Q13's
    fallback).
  - `net-snmp`'s `snmptrapd` and `snmpwalk` are packaged for Debian 13, so CI
    can test interop against the reference implementation.

## 2. The model

### 2.1 Alarms and notifications

Every trap is one of two kinds:

- **An alarm** is a condition that is raised and later cleared. It has:
  - a **severity** on the ITU X.733 scale: critical, major, minor, warning,
    indeterminate, cleared;
  - an **alarm id** that names the instance, so a manager can pair its raise
    and clear. Examples: the KEK on node `cm-1`; trunk `t-7`; disk `/var/lib`
    on `media-2`;
  - a **probable cause**.

  Raise and clear are sent once per transition. A condition that flaps is
  damped (§2.6). The system keeps an **active alarm table**: what is raised
  now, since when, at what severity. A manager that missed a trap
  (UDP loses them) or restarted can read the table instead of guessing.
- **A notification** is something that happened, with nothing to clear:
  `user.created`, `pstn.number_bought`, `conference.webinar_live`,
  `call.ended`.

The catalog (§2.3) says which kind each trap is. Today's raise/clear event
pairs become alarms. Today's threshold events become alarms too, each gaining
the clear it lacks.

### 2.2 Who sends what

Three senders. Each exists because the others can't see what it reports.

1. **The event emitter**, in the events server. It reads the event stream
   through its own consumer group, `snmp`, as the webhook dispatcher does.
   So every event becomes at most one trap per region, however many events
   servers run, and nothing is lost while one restarts. It covers every event
   from every binary that publishes, from sites (`origin_site`) and from the
   admin's watchdog. It also keeps the active alarm table in Postgres
   (`snmp_alarms`), so a raise on one events server and its clear on another
   still pair.
2. **The node's own sender**, in every binary, `fcp-snmp`'s `NodeTraps`. It
   reports what the central path can't, because it is about the central path
   or because the node is the only witness:
   - **its own lifecycle:** `fcpNodeStarted` (with SNMPv2-MIB `coldStart`
     semantics) and `fcpNodeStopping`;
   - **its own checks turning red and green:** `fcpCheckFailed` and
     `fcpCheckRecovered`;
   - **losing a dependency:** Redis, the database, the settings admin, or the
     events server it posts to.

   It sends straight to the managers over UDP. It needs nothing but its
   configuration, which comes from the settings store and survives in the
   last-known-good file when the admin can't be reached. These are the traps
   still sent when Redis or the events server is down.
3. **The watchdog**, in the admin that holds the sweep lock. It sends
   `fcpServiceDown`/`fcpServiceUp` directly for nodes whose beacons stop, as
   well as publishing the event. A dead node sends nothing, and a dead events
   server can't emit its own death; the watchdog sends the alarm without
   depending on either. A second admin covers the first: the lock moves to
   it.

Duplicates are allowed where they mean something. When Redis goes down, every
node that loses it sends its own `fcpDependencyLost`, each from its own agent
address, and the manager correlates them. That is what a NOC expects.

### 2.3 The catalog, the MIB, and "just about everything"

**The catalog.** A new crate, `fcp-snmp`, holds `TRAPS`, one entry per trap:

- its OID and name;
- alarm or notification;
- default severity and probable cause;
- its varbinds;
- the event type it comes from, if any.

It works the way the settings catalog does:

- **Every `PlatformEvent` type is listed**: mapped to a trap, or marked
  `not_a_trap` with a reason. A catalog test fails on an event type missing
  from it, so a new event can't be forgotten. "Just about everything" is
  enforced, and each exception is written down.
- **The MIB is generated** from the catalog, as `docs/SETTINGS.md` is:
  `docs/snmp/FCP-MIB.txt`, SMIv2. CI checks it is current
  (`FCP_WRITE_MIB=1` rewrites it) and runs `smilint` (libsmi) at level 6. A
  trap in code that isn't in the MIB, or a MIB that doesn't compile, fails
  the build.

**The OID tree**, under the enterprise number `1.3.6.1.4.1.<PEN>` (§6 Q1):

```
fcp(<PEN>).fcpMIB(1)
  fcpNotifications(0)           -- the traps
    fcpSystemTraps(1).0         -- node, service, cluster, site, KEK, storage, backup, settings
    fcpTelephonyTraps(2).0      -- trunks, PSTN, emergency, SIP security
    fcpServiceTraps(3).0        -- conference, queue, voicemail, flows, recording, speech, email, push
    fcpEventNotification(100)   -- one generic notification for every other event
  fcpObjects(1)
    fcpTrapObjects(1)           -- the varbinds every trap carries
    fcpNodeTable(2)             -- the agent's: one row per service (§2.7)
    fcpAlarmTable(3)            -- the agent's: the active alarm table
    fcpCounters(4)              -- calls, registrations, traps sent/dropped
  fcpConformance(2)
```

Each family's traps sit under a `0` arc (`fcpMIB.0.<family>.0.<n>`), so
every notification's next-to-last arc is 0 and it maps back to SNMPv1
(RFC 2578 §8.5).

**Typed or generic.** Operational traps get an OID and typed varbinds each.
That covers the `system`, telephony and service-health traps, about 70 in
all (with §2.4's new ones), and lets a manager write a rule on, say,
`fcpTrunkDown`'s `fcpTrunkName` without parsing text. Every other event
(per-call, per-room, business) goes out as `fcpEventNotification`. That one
OID carries `fcpEventType` (`conference.hand_raised`), the tenant, the
severity and the event's JSON as `fcpEventDetails`, cut at 1,000 bytes. So
all 183 types can be traps without 183 OIDs, and a new event is a trap the
day it is added.

**What every trap carries**, after `sysUpTime.0` and `snmpTrapOID.0`:

| Varbind | Meaning |
|---|---|
| `fcpTrapSeq` | per sender, increasing; a gap shows a lost trap |
| `fcpTrapTime` | when it happened (DateAndTime) |
| `fcpNodeId`, `fcpServiceKind`, `fcpHost`, `fcpRegion`, `fcpSiteId` | where it happened |
| `fcpTenantId` | whose, where there is one |
| `fcpSeverity`, `fcpAlarmId`, `fcpProbableCause` | alarms only |
| `fcpText` | one line a person can read |

### 2.4 New alarm sources

For "just about everything" to mean the system's health and not only its
events, these are added:

- **Checks.**
  - The admin's reconcile raises `system.check_failed` and
    `system.check_recovered` per check transition, as an event. That reaches
    the event emitter and webhooks too.
  - The node's own sender raises them directly.
  - Severity: major for a required check, warning for one that isn't.
- **Process resources** on the beacon: CPU percent, RSS, open file
  descriptors against their limit, threads, and the Tokio runtime's
  queue depth where cheap. All are read from `/proc/self`. Thresholds raise
  `fcpProcessResourceHigh` (cleared below the threshold less a hysteresis).
- **Load and pipeline thresholds**, judged by the admin from beacons and
  stores:
  - registrations falling by more than a set share in a minute;
  - a trunk's failed-call ratio;
  - the CDR stream's pending entries and spool backlog;
  - `jobs_queued` and `jobs_failed`;
  - the event stream's consumer lag;
  - a read replica's lag;
  - Redis memory against `maxmemory`.
- **Certificates.**
  - Every TLS identity a node serves (SIP TLS, HTTPS, the link, BFCP,
    WebRTC's DTLS) and the STIR/SHAKEN signing certificate are reported on
    the beacon with their `notAfter`.
  - `fcpCertificateExpiring` warns at 30 days, goes major at 7 days, and is
    critical once the certificate has expired.
- **Bursts of errors**, off by default: more than N `ERROR` log records a
  minute from one service raise `fcpLogErrorBurst`. The log viewer's records
  are already counted at the source.
- **Clears for today's one-way threshold events:**
  `queue.service_level_warning`, `billing.balance_low`,
  `media.quality_warning` and `speech.cap_near` gain recovery events.

Thresholds live in the settings store: platform defaults, overridden per
service kind. Each has a value, a hysteresis and a minimum duration.

### 2.5 Protocol

- **Versions:** SNMPv2c and SNMPv3. SNMPv1 traps aren't sent (§6 Q2).
- **Traps and informs, per destination.** An InformRequest is acknowledged and
  retried: timeout 5 s, 3 retries. The emitter commits its stream position
  only after an inform is acknowledged or has run out of retries.
- **SNMPv3 USM** (RFC 3414, RFC 7860):
  - authentication by HMAC-SHA-256 (the default), SHA-384, SHA-512, or SHA-1
    for older managers;
  - privacy by AES-128 (RFC 3826, the default), with AES-192/256 by the
    Blumenthal key extension that net-snmp and most managers use;
  - MD5 and DES refused (§6 Q12);
  - security levels `authPriv` (the default) or `authNoPriv`.
- **Engine IDs.**
  - Each sending process has an engine ID (RFC 3411 format, enterprise
    number plus a stable node id) and `engineBoots`. `engineBoots` is kept
    beside the last-known-good settings file, so it survives restarts, as
    RFC 3414 requires.
  - Traps are sent with the sender as the authoritative engine. A manager
    configures the user per engine ID, so the page shows every node's.
  - Informs discover the receiver's engine (RFC 3414 §4) and cache it.
- **Transport:** UDP to the manager's port 162 by default, IPv4 and IPv6.
  TLS/DTLS transport (RFC 6353) isn't planned (§6 Q2).

### 2.6 Destinations, filters, limits

- **Destinations** are content, in `snmp_destinations`. Each has:
  - name and address;
  - version, community or v3 user, keys sealed at rest as every other secret;
  - trap or inform;
  - filter and rate limit;
  - enabled.

  A destination belongs to the platform or to one site (§2.8).
- **Filters**, per destination:
  - a minimum severity;
  - families and event types included or excluded;
  - tenants;
  - service kinds.

  **The default filter** sends every alarm and every operational
  notification: the `system`, telephony and service-health traps. It
  doesn't send `fcpEventNotification` for the high-volume families (`call`,
  `media`, `registration`, `presence`, `line`, `sip`, `ivr`, `flow`). At
  100 calls a second those would be several hundred traps a second, which
  would bury the alarms. Every trap can be switched on in the filter; the
  default only chooses what is sent before anyone touches it (§6 Q4).
- **Damping.** An alarm that raises and clears more than 4 times in 10 minutes
  is held raised as `flapping` until it has been clear for 5 minutes. Then one
  clear is sent.
- **Rate limits.** Each destination defaults to 50 traps a second with a
  burst of 200. Alarms jump the queue ahead of notifications. What is dropped
  is counted, and `fcpTrapsDropped` is sent once a minute while dropping
  lasts.
- **Visibility.**
  - Every trap and inform is counted per destination and outcome in
    `fcp_snmp_traps_total`.
  - The last 1,000 sent are kept per events server for the page.
  - An inform that fails all its retries raises the alarm
    `fcpDestinationUnreachable` toward the other destinations, the page and
    `/metrics`.
- **A test trap** (`fcpTestTrap`) is sent from a destination's page through
  each sender (events server, the admin, and a chosen node). This proves the
  manager has the user and engine ID for each.

### 2.7 The agent (polling)

Traps alone leave the manager unable to ask. Each node can run a read-only
SNMP agent, off by default and bound to a node-scoped address. It is SNMPv3
only, or v2c with a read community if the operator chooses, and answers:

- **SNMPv2-MIB `system`:** `sysDescr`, `sysObjectID`, `sysUpTime`,
  `sysName`, `sysContact`, `sysLocation`, plus `snmpEngine` and the SNMPv2
  counters. Basic discovery and uptime then work in any manager.
- **This node's row of `fcpNodeTable`** and its counters: calls, registrations,
  checks, resources, settings version, traps sent and dropped.
- **On the admin, the whole cluster:**
  - every service's row (from `service_instances`), sites' included;
  - the active `fcpAlarmTable`.

  A manager can then poll one address for the cluster's state and resync
  alarms after a gap.

There is no SET: configuration stays in the admin. HOST-RESOURCES-MIB and
IF-MIB are the host's business (the OS's snmpd), not FCP's. The operator's
guide says so.

### 2.8 Sites

- A site's nodes send their node traps to the site's destinations: the
  customer's own NOC.
- The site's events server emits the site's events to the same
  destinations.
- The site's events and services also come up the link, as they do today. So
  the cloud's emitter can send them, marked with `fcpSiteId`, to the cloud's
  destinations, when a cloud destination's filter includes sites.
- Site destinations are made at the cloud on the site's page. They are
  journaled down with their keys opened for the link's mutual TLS and
  sealed again by the site, as identity providers' secrets are. A site's admin refuses to change them
  (`managed_by`).

### 2.9 Configuration

- **`[snmp]` in the settings catalog**, live:
  - enabled;
  - the engine ID's node part (defaulting to the node id);
  - `sysContact` and `sysLocation`;
  - the agent's bind and its v3 user or community;
  - the damping, rate and threshold settings.
- The agent's bind is node-scoped, and it moves with a 30 s grace as other
  listeners do (L5).
- Destinations are content (§2.6). The events server and the admin read
  them from the database. Nodes get them from the admin's settings delivery
  (`GET /internal/v1/settings`), which gains them as a new part: secrets
  delivered sealed only to the nodes that send. Nodes keep them in the
  last-known-good file, so a node keeps sending with the admin gone.

## 3. The API and page

- **API**, for platform administrators, `snmp_manage`:
  - `/api/v1/system/snmp/destinations` (CRUD, `test`, `deliveries`);
  - `/api/v1/system/snmp/alarms` (the active alarm table and its history);
  - `/api/v1/system/snmp/catalog` (every trap, its OID, kind, default
    severity and the event it comes from);
  - `/api/v1/system/snmp/engines` (every sender's engine ID);
  - `/api/v1/system/snmp/mib` (the MIB to download);
  - `/sites/{id}/snmp/destinations` for a site's own.
- **System › SNMP:**
  - destinations with a filter builder and Send test trap;
  - active alarms, with their history and acknowledge (an acknowledgement is
    a note for the page, not a trap);
  - recent traps;
  - the catalog, searchable, with each trap's default on or off;
  - engine IDs;
  - thresholds;
  - the MIB to download.
- **Events and webhooks.** `system.check_failed`/`_recovered` and the new
  threshold and certificate alarms are events like any other, so a tenant's
  webhooks and the platform's event stream see the platform-scoped ones. A
  tenant's own events stay the tenant's.

## 4. How it is proved

- **A stand-in receiver.**
  - `fcp_testkit::snmp::StandInManager` decodes v2c and v3 (it knows the
    users and keys) and records each trap's OID and varbinds.
  - It answers informs, or doesn't when told to.
  - Every phase's tests use it, as the PSTN and KMS stand-ins are used.
- **The reference implementation.** CI installs net-snmp's `snmptrapd` and
  `snmpwalk`:
  - the stack test sends every trap kind through v2c, v3 `authPriv` with each
    algorithm, and informs, and checks `snmptrapd` logs them decoded against
    `FCP-MIB`;
  - `snmpwalk` reads the agent.
- **The MIB.** `smilint -l 6` on the generated MIB, and the catalog test that
  every event type is mapped or excused.
- **Failure cases.** In the binaries' tests:
  - Redis taken away: every node's `fcpDependencyLost`;
  - the events server killed: the watchdog's `fcpServiceDown`;
  - a node killed: the same;
  - a check failing and recovering;
  - a flapping alarm;
  - a destination that stops answering informs.
- **D8 by hand.** A real manager on a VM: LibreNMS or Zabbix with the MIB
  loaded, and the alarms seen raised and cleared.

## 5. Phases

- **N0, proof of the library.** Done (v0.25.826): `snmp2` could not build a
  trap, so the decision point was taken — `fcp-snmp` on `rasn-snmp`'s types
  with RustCrypto.
  - `fcp_snmp`: v2c and v3 messages (`message`), USM with SHA-1/224/256/384/512
    and AES-128/192/256 with Blumenthal's key extension (`usm`, checked
    against RFC 3414's key vector), the engine ID in RFC 3411's text format
    with boots kept on disk (`engine`), and `TrapSender` sending traps and
    informs — discovery, the time window corrected once, an engine replaced
    rediscovered once, retries.
  - `fcp_testkit::snmp`: `StandInManager` (v2c and v3 traps and informs,
    discovery answered, silence on demand) and `NetSnmp` (`snmptrapd`,
    `snmptrap`, `snmpinform`, from `FCP_NETSNMP_DIR` or the PATH;
    `FCP_SNMP_TESTS=required` in CI).
  - `crates/fcp-testkit/tests/snmp.rs`: ours to `snmptrapd` and net-snmp's to
    the stand-in, v2c and every auth and priv pair, traps and informs, wrong
    passwords and communities refused, an unanswered inform sent three times.
- **N1, `fcp-snmp`.** Done (v0.25.827); the encoder, sender, USM and
  engine came in N0.
  - `fcp_snmp::catalog`: 63 typed traps (31 system and `fcpTestTrap`, 17
    telephony, 14 service; an alarm is a raise and a clear that names it),
    39 objects, and all 183 event types — 47 to a typed trap (the payload
    choosing raise or clear for four), 133 generic (with what a caller said
    or keyed left out of the details: `call.transcript`'s text,
    `media.dtmf_received`'s digit, `ivr.input_gathered`'s input,
    `voicemail.transcribed`'s transcription) and three never a trap
    (`system.health_check`, `queue.stats_snapshot`, `sip.message_captured`).
    `emitted_trap` gives the emitter's trap, none where the node or the
    watchdog sends it.
  - `docs/snmp/FCP-MIB.txt` generated by `fcp_snmp::mib`, checked by
    `docs_snmp_fcp_mib_is_the_catalog` (`FCP_WRITE_MIB=1` rewrites it).
  - `crates/fcp-testkit/tests/snmp_mib.rs`: `smilint -l 6` says nothing, and
    `snmptrapd` with the MIB loaded names every trap and object as the MIB
    does. CI installs `smitools`; the IETF base MIBs (from net-snmp's
    source) are kept in `crates/fcp-testkit/mibs`, or `FCP_MIB_DIR` names
    others (v0.25.891: CI downloaded them on every run until a 503 failed one).
- **N2, destinations and the event emitter.** In two parts. N2a done
  (v0.25.828): `fcp_core::snmp` (`SnmpDestination`, `SnmpFilter`,
  `SnmpStore`), `snmp_destinations` (migration 200; the community and both
  v3 passwords sealed and in the re-encrypt pass), `/api/v1/system/snmp/
  {destinations, destinations/{id}, destinations/{id}/test, catalog, mib}`
  for platform administrators under `system_config` (as every System page,
  not a separate `snmp_manage`), the admin's engine (`engine_id_text(node
  id)`, boots beside its settings cache) sending `fcpTestTrap` as a trap or
  an inform, `fcp_snmp::notify` laying out a notification's varbinds and
  `fcp_snmp::destination` speaking to a kept destination; proved by
  `fcp-api-core/tests/api_postgres/snmp.rs` against the stand-in manager.
  N2b done (v0.25.829): the event emitter.
  - `[snmp]` on the events server (enabled, the consumer group, damping, the
    dropped report, how often destinations are read again, alarm history),
    all live.
  - `fcp_snmp::events::prepare`: an event's JSON made a typed trap (its own
    objects, text and alarm instance read from the payload, a storage
    alarm's severity from its level, a trunk's from its status) or the
    generic notification at `indeterminate`; `fcp_snmp::filter::passes`
    (exclusions win, `include` adds to the default, the minimum severity
    applies to everything, a clear judged by its raise's severity).
  - The `snmp` consumer group in the events server (`src/snmp.rs`), where it
    has its database and the bus is Redis. A new group starts at `$`: the
    stream's history is not news (`RedisStreamConsumer::ensure_group_at`).
    An entry from another region is that region's; one whose alarm could
    not be written is claimed and taken again; an entry is acknowledged
    once every destination has sent, been answered, given up or dropped.
  - `snmp_alarms` (migration 201): a row per raise, the active table those
    not cleared, pairing a raise on one events server with its clear on
    another; a raise sent when new or at another severity, a clear when
    something was raised; flapping (more than `flap_raises` raises in
    `flap_window_secs`) held raised until clear for `flap_quiet_secs`, then
    one clear.
  - Per destination: a token bucket (`rate_per_sec`, `burst`), alarms ahead
    of notifications, at most `burst` notifications queued and the rest
    dropped and counted, `fcpTrapsDropped` while dropping, informs 32 at a
    time, `fcpDestinationUnreachable` raised when an inform runs out of
    tries and cleared when one is answered, sent to the other destinations.
  - `snmp_deliveries`: what was sent, written by each events server once a
    second and kept to the last 1,000 per destination in Postgres (not per
    server, as §2.6 said, so the page sees every server's);
    `fcp_snmp_traps_total` on the events server's `/metrics`;
    `/api/v1/system/snmp/alarms` (`?all=true` for history) and
    `…/destinations/{id}/deliveries`.
  - Proved by `fcp-events-server/tests/snmp.rs` against two stand-in
    managers (v3 informs, v2c traps).
  - The test trap through the events server and a chosen node moves to N3,
    where every sender gains its engine and the page its engines.
- **N3, nodes and the watchdog.** In two parts. N3a done (v0.25.830): every
  binary sends its own traps.
  - `fcp_snmp::NodeTraps`: `fcpNodeStarted` once per process,
    `fcpNodeStopping` waited for up to 2 s, `fcpCheckFailed`/`Recovered`
    (major for a required check, warning for another) and
    `fcpDependencyLost`/`Restored`, the alarm instance
    `<raise>/<name>@<node>`. Only transitions are sent: a raise when not
    raised (or raised at another severity), a clear when raised. Each
    destination's filter is obeyed; no rate limit at a node (it sends a
    handful), and nothing in the alarm table (a node may have no database:
    these are the traps sent when it cannot be reached). Every destination
    at once, so one not answering its informs holds up no other.
  - Owned by the settings client: a node whose settings are delivered
    takes the destinations from `GET /internal/v1/snmp/destinations` by its
    settings token (secrets opened; a digest as the version, `304` while
    it holds; asked every 30 s, since destinations move no settings
    version), keeps them in `<node>.snmp.json` beside its last-known-good
    settings and starts on that when the admin is down. The admin's own
    client reads its store. One engine per process, its boots in
    `snmp-engine-boots-<engine id>` beside the settings cache (a file per
    engine: the single-node layout has every process in one directory);
    the admin's test traps and the events server's emitter send from it.
  - Reported by the service beacon (`fcp_cluster::HealthTraps`, asked of
    the settings client through `SettingsBeacon::traps`), so every binary
    with a beacon sends without code of its own: its start, each round's
    checks, Redis as a dependency, and its stop. A check is the node's own
    or a dependency's (`Check::dependency`: the database probes, the HTTP
    checks of services it calls, a site's cloud); the settings admin is a
    dependency when it cannot be reached. The disk check is left to the
    storage alarms. A binary without Redis has no beacon and sends none.
  - Proved by `fcp-testkit/tests/snmp_node.rs` (transitions, filters, a
    silent inform destination, destinations changed) and
    `fcp-registrar/tests/snmp.rs`: a registrar against a real admin, its
    Redis cut and restored, stopped, and started again on its
    last-known-good destinations with the admin gone.

  N3b done (v0.25.831): the watchdog, check events, and tests from a node.
  - The admin holding the sweep lock sends `fcpServiceDown` (critical,
    `fcpPeerNodeId`, instance `fcpServiceDown/<node>`) straight to the
    managers when a platform node's beacon goes, and `fcpServiceUp` when
    that node comes back: judged from the kept record (`stopped`), not from
    what this admin sent, since the lock may have moved to it since. A node
    that stopped on purpose said so itself (`fcpNodeStopping`), so the
    watchdog says nothing, and nothing when it is back either (v0.25.881:
    D8 found a restart's return cleared an alarm never raised). A site's
    nodes are its own (§2.8). Sent from the admin's own sender, which needs
    its settings from the store (`[settings] node_token`), and is woken
    when a destination is made, changed or deleted.
  - `system.check_failed` and `system.check_recovered` (service, kind,
    host, site, check, required, error), said once per transition by the
    sweep from the beacons' records, a first record already failing
    included; `kek`, `redis` and `disk` are left to their own events. For
    webhooks and the event stream: the node sent its own trap, so the
    catalog maps them to `fcpCheckFailed`/`Recovered` and the emitter sends
    nothing.
  - `POST …/destinations/{id}/test?node=<id>`: the test asked of a node
    through Redis (`snmp:test:<node>`, taken by its beacon within a beat,
    answered at `snmp:test-answer:<request>`), waited for up to 40 s, the
    answer naming the node and the engine it sent from; `503` when no node
    answers. The events server is a node like any other.
  - Every service's engine id on the Services list (`snmp_engine_id`)
    rather than a route of its own: the list is every sender.
  - Proved by `fcp-registrar/tests/snmp.rs`: its database cut and back, a
    test from it, killed (the watchdog's `fcpServiceDown` from the admin)
    and back (`fcpServiceUp`), and stopped (nothing from the watchdog).
- **N4, new alarm sources.**
  - Process resources on the beacon.
  - The admin's threshold engine over beacons and pipelines (registrations,
    trunk failure ratio, CDR backlog, jobs, stream and replica lag, Redis
    memory).
  - Certificates and their expiry.
  - Clears for today's one-way threshold events.
  - The log error burst (off by default).

  N4a done (v0.25.832): process resources and certificates.
  - Every beacon carries `process` (CPU since the last beat in percent of
    one CPU, and the CPUs it may use; RSS and the memory it may use, its
    cgroup's limit or the machine's; open files and their soft limit;
    threads; Tokio's live tasks and global queue), read from `/proc/self`
    and the cgroup (`fcp_cluster::process`), and `certificates` (name, file,
    subject, `notAfter`). Each certificate is read by `fcp_core::tls::Reloading`
    at every build from the files it is built from, so all sixteen binaries
    report theirs and a renewal in place is seen within a check; the
    STIR/SHAKEN signing certificate (`signing_cert_path`) is noted when the
    signer is built. WebRTC's DTLS certificate is made per process and not
    reported.
  - The admin holding the sweep's lock judges every service that is up,
    sites' included, each sweep (5 s), against `[alarms]` in its settings:
    `process` (CPU, memory and open files in percent of what the process may
    use, threads, the queue; 0 is off; a hysteresis in percent of the
    threshold; `for_secs` over before it is said), `process_by_kind` in its
    place for a kind, and `certificates` (`warning_days` 30, `major_days`
    7). All are live.
  - `system.process_resource_high`/`_normal` (major) and
    `system.certificate_expiring` (warning, major, then critical once ended:
    said again at each level) and `system.certificate_renewed`, for webhooks
    and the emitter's `fcpProcessResourceHigh`/`Normal` and
    `fcpCertificateExpiring`/`Renewed`. What was told is kept in
    `threshold_notices` (migration 202), so an admin taking over the sweep
    clears what the last raised; a certificate held no more, a threshold
    turned off and a service forgotten are cleared too. A service that is
    down is not judged, and what it raised stays.
  - The Services list and a service's page show its process and
    certificates.
  - Proved by `fcp-registrar/tests/snmp_thresholds.rs`: a registrar whose
    SIP TLS certificate ends in ten days and whose threads pass a threshold
    of one, through the admin and the events server to a stand-in manager;
    the threshold turned off live and the certificate renewed in place.

  N4b done (v0.25.833): the pipeline thresholds.
  - A library keeps a number on the beacon with
    `fcp_core::service_health::set_gauge`, merged into the load each beat:
    the CDR spool's `cdr_spool_bytes` and `cdr_spool_oldest_secs`, a read
    replica's `replica_lag_ms` and `replica_unreachable`. Jobs add
    `cdr_stream_length`, `cdr_stream_pending` and `cdr_dead_letters` to
    `jobs_queued` and `jobs_failed`; the events server its consumer groups'
    `event_lag`/`event_pending` and `snmp_event_lag`/`snmp_event_pending`
    (`XINFO GROUPS`, every 5 s; the lag needs Redis 7).
  - `[alarms] load`: rules by key, for a kind or every kind (a kind's own
    wins), each with `above`, `for_secs` and a hysteresis. The defaults are
    in `docs/SETTINGS.md`. `system.load_high`/`_normal`, mapped to
    `fcpLoadHigh`/`Normal`; a key reported no more, or whose rule went, is
    cleared.
  - `[alarms] registrations`: the platform's live registrations (the
    database's; a Redis registration store is not counted) against the most
    seen within `window_secs` (60): a fall by more than `drop_percent` (30)
    from at least `min_registrations` (50) is
    `system.registrations_dropped`, and back within half of it
    `system.registrations_recovered` (`fcpRegistrationsDropped`/
    `Recovered`). A slow fall is not said.
  - `[alarms] trunks`: once a minute, each trunk's calls that started within
    `window_secs` (300) from the CDRs; over `failure_percent` (50) failed of
    at least `min_calls` (20) is `system.trunk_failures_high`, and under it
    less a fifth, or too few calls to judge, `_normal`
    (`fcpTrunkFailuresHigh`/`Normal`).
  - `[alarms] redis_memory_percent` (85): the cluster's Redis's
    `used_memory` against its `maxmemory` (`INFO memory`, each sweep; none
    set is not judged), `system.redis_memory_high`/`_normal`
    (`fcpRedisMemoryHigh`/`Normal`).
  - Proved by the judge's tests and `fcp-registrar/tests/snmp_thresholds.rs`
    (a read replica on a closed port reaching the manager as `fcpLoadHigh`
    for `replica_unreachable`; the events server's gauges on its record).

  N4c done (v0.25.834): the one-way warnings cleared, and errors counted.
  - `queue.service_level_recovered` once a queue that was warned is back at
    its threshold (or its warning is turned off):
    `fcpQueueServiceLevelRecovered`.
  - `billing.balance_recovered` when a credit brings a balance back to its
    low-balance threshold: `fcpBalanceRecovered`.
  - `speech.cap_cleared` from the admin's cap sweep, when the month turns
    (`reason` `month`) or the cap is raised or removed (`cap`): the
    warning's notice is marked cleared (`speech_cap_notices.cleared_at`,
    migration 203) and raised again if it is passed again. It clears
    `fcpSpeechCapNear` and `fcpSpeechCapReached` for that month. A cap
    raised from reached to near clears nothing until it is under 80 %.
  - `media.quality_warning` is not cleared: no binary sends it.
    `fcpMediaQualityPoor` and `fcpMediaQualityRecovered` stay in the MIB
    for when one does.
  - Every service counts its error lines by the minute as
    `log_errors_per_min` in its beacon's load. It is judged only when the
    platform gives it a rule, so it is off by default. For example:
    `[[alarms.load]] key = "log_errors_per_min" above = 50` raises
    `fcpLoadHigh` for a service logging over 50 errors a minute.

  N4 is complete.
- **N5, the agent.**
  - The read-only agent on each node: `system` group, its row and counters.
  - The admin's cluster `fcpNodeTable` and `fcpAlarmTable`.
  - Proved by `snmpwalk`.

  N5 done (v0.25.835): the agent.
  - `fcp_snmp::agent::Agent`: GET, GETNEXT and GETBULK over v2c (a read
    community, compared in constant time; a wrong one is dropped and
    counted) and SNMPv3 with the node's engine (the trap engine, its boots
    kept). net-snmp discovers it and syncs its clock. A user is taken at
    its own level only. Wrong engine, user, level, digest, decryption or
    time window are answered by the `usmStats` Report a manager expects.
    SET is `notWritable`. A bulk answer is cut to the manager's
    `msgMaxSize`.
  - It answers `system` (`sysObjectID` is `fcpAgents.<kind>`: a new arc,
    `fcpMIB 3`), the `snmp` counters, `snmpEngine`, `usmStats`, and FCP's
    objects (`fcp_snmp::tables`):
    - `fcpNodeTable` (`fcpObjects 2`), indexed by the node's name: kind,
      host, version, region, site, status, started, last seen, failing
      checks, CPU, memory, open files, threads, settings version;
    - `fcpNodeLoadTable` (`fcpObjects 5`), by node and load name (48
      characters at most, so two names fit in an OID): every gauge on the
      beacon;
    - `fcpAlarmTable` (`fcpObjects 3`), by the alarm's row id: name, trap,
      level, node, kind, tenant, raised, changed, flapping, text;
    - `fcpCounters` (`fcpObjects 4`): traps sent and failed, alarms
      active, critical and major, nodes up and down.

    The MIB carries them all, with `fcpAgentObjectsGroup` optional in the
    compliance. Two columns are named apart from the varbinds they would
    clash with: `fcpNodeStartedAt`, `fcpAlarmLevel`.
  - `[snmp_agent]` on every binary (not `[snmp]`, which the events server
    already uses for its emitter). It holds `enabled` (off), `bind`
    (node-scoped, `0.0.0.0:1161`), `community`, one v3 `user` with its
    protocols and passwords (SHA-2 and AES only), `contact` and `location`.
    Every key is live. The settings client runs the agent, so only a node
    whose settings the admin delivers has one. A new `bind` closes the old
    socket and opens the new one. There is no 30 s grace as other
    listeners have: a poll is one datagram, and the manager retries it.
  - A node answers for itself: its row from the record its beacon last
    wrote (`fcp_core::service_health::last_record`), its load and its
    trap counts. The admin answers for the cluster: every row of
    `service_instances` (sites' too), the active alarms, and the counts,
    read every 5 s while its agent is on (`fcp-admin/src/snmp_agent.rs`).
  - The events server now keeps the alarm table with no destination, so a
    manager that only polls still sees the cluster's alarms.
  - Proved by `fcp-testkit/tests/snmp_agent.rs` (net-snmp's `snmpwalk` and
    `snmpbulkwalk` over v2c and v3 under every algorithm) and
    `fcp-registrar/tests/snmp_agent.rs`. That test starts an admin, an
    events server and a registrar. It walks the admin's `system`,
    `fcpNodeTable`, `fcpCounters` and an `fcpAlarmTable` with the
    registrar's alarm in it. It walks the registrar's own row over v3 with
    its `sysObjectID`. Then it moves the registrar's agent by a node
    setting and turns it off.

  N5 is complete.
- **N6, the page.**
  - System › SNMP: destinations and filters, alarms, recent traps, catalog,
    engines, thresholds, MIB.
  - The dashboard's active alarm count.
  - A Playwright test against the stand-in.

  N6 done (v0.25.836): the page.
  - System › SNMP (`SnmpPage.tsx`, platform administrators) has six tabs.
    The MIB downloads from the header, which also says when the
    enterprise number is the placeholder.
    - **Alarms:** the active table, or the history. An alarm is
      acknowledged with a note and the acknowledgement taken away again.
    - **Destinations:** v2c or v3, traps or informs. The filter covers the
      least severity, the service kinds, and what to also send and never
      send, suggested from the catalog. A filter naming nothing is refused
      and says why. Secrets are typed, never shown, and kept when left
      empty. Each destination has Test, the traps it was sent, edit and
      remove.
    - **Recent traps:** what was sent to every destination.
    - **Catalog:** traps and events, searchable. Each event shows what it
      becomes and whether the default filter sends it.
    - **Engines:** every service's engine ID, for a manager's v3
      `createUser -e`.
    - **Thresholds:** the admin's `alarms.*` and `snmp_agent.*` as they
      are, with a link to edit them in System › Configuration.
  - An acknowledgement is a note for the page, never a trap
    (`snmp_alarms.acknowledged_at`/`_by`/`_note`, migration 204).
    - `POST` and `DELETE /system/snmp/alarms/{id}/acknowledge`; only an
      active alarm can be acknowledged.
    - A raise at another severity takes the acknowledgement away, so a
      worse alarm is looked at again.
  - `GET /system/snmp/deliveries`: the last 1,000 traps across every
    destination, each with its destination's name.
  - The engines are `/system/services`' `snmp_engine_id`: no new route.
  - The dashboard's Active alarms tile shows how many alarms are raised,
    how many are critical or major, and how many are not acknowledged.
  - Proved by `fcp-api-core/tests/api_postgres/snmp.rs` and
    `e2e/snmp.spec.ts`. `fcp-admin/tests/ui.rs` seeds two alarms and a
    delivery, and starts a stand-in manager. It checks that the page's
    test trap reached the manager.

  N6 is complete.
- **N7, sites and the guide.**
  - Site destinations journaled down and enforced at the site.
  - The cloud sending site traps marked with `fcpSiteId`.
  - `docs/SNMP_GUIDE.md`: setting up Zabbix, LibreNMS and net-snmp
    `snmptrapd` with the MIB, v3 users per engine ID, the default filter, and
    what each alarm means and what to do.
  - D8 by hand.

  N7 done (v0.25.837): sites and the guide.
  - A site's own destinations are rows of `snmp_destinations` with its
    `site_id` and `tenant_id` (migration 205). A check keeps the two set
    together, and the journal's trigger names the tenant, so the
    platform's rows (neither set) are never synced.
    - `/sites/{id}/snmp/destinations` (list, create, change, delete) is
      under `site_read`/`site_manage`, within the caller's tenant. Names are
      unique per site, secrets are kept when not given, and nothing secret
      is returned.
    - The tenant's slice and the change feed carry them as
      `snmp_destinations`, their secrets opened for the link's mutual TLS.
      The link keeps its own site's as the site's platform's destinations,
      sealed by the site's store, and drops another site's. So the site's
      events server and nodes send to them with nothing new.
    - A site's admin refuses writes to `system/snmp/destinations`
      (`managed_by`). A test trap stays the site's own.
  - `SnmpFilter.sites`, off by default: a cloud destination is sent what
    happens at sites, marked with `fcpSiteId`, only when it asks.
  - The Sites page's site dialog has the site's SNMP destinations, the same
    form as System › SNMP's without the test and history, which are the
    site's. The platform's form gains the sites switch.
  - [`SNMP_GUIDE.md`](SNMP_GUIDE.md) is the operator's guide: the MIB and
    the placeholder enterprise number, destinations and the default filter,
    v3 users per engine ID, polling, `snmptrapd`, Zabbix and LibreNMS, and
    every alarm with what to do.
  - Proved by `fcp-api-core/tests/api_postgres/snmp.rs` (the routes, the
    journal, another tenant refused; the route matrix seeds one) and
    `fcp-link/tests/snmp.rs`. That test makes a destination for the
    enrolled site and one for another site of the tenant. Only the first
    reaches the site's database, its community intact, and its change and
    removal follow.
  - D8 by hand is left for the owner's go.

## 6. Questions

1. **The enterprise number.** OIDs need a Private Enterprise Number from IANA.
   It is free, and asked for at iana.org by the organisation (Feryx) with a
   contact. It usually takes a few days to a few weeks.
   - **Recommended:** you apply now. N0–N1 use a placeholder constant that
     is swapped before the MIB ships.
   - Or Feryx already holds one.
   - **Agreed:** Feryx has none and applies. Until it is assigned, the
     enterprise arc is `1.3.6.1.4.1.32473`, the documentation PEN
     (RFC 5612). It is one constant in `fcp-snmp` and the generated MIB says
     it is a placeholder. No release notes call the MIB stable before the
     real number replaces it. A manager loading the placeholder MIB would
     need it loaded again after the swap.
   - **Assigned 2026-12-18:** IANA gave Feryx 68132. v0.25.838 moved every
     OID, and every engine ID, under it.
2. **Versions.**
   - **Recommended:** v2c and v3, with v3 the default for a new destination.
     No v1, no TLS/DTLS transport.
   - Or v3 only.
3. **Traps or informs.**
   - **Recommended:** either, per destination.
   - Or informs only, for reliability at the cost of a manager that must
     answer.
4. **What is on by default.**
   - **Recommended:** every alarm and operational notification on. The
     high-volume families (call, media, registration, presence, line, sip,
     ivr, flow) are catalogued and available but off until a destination's
     filter includes them.
   - Or every event on.
5. **Who sends.**
   - **Recommended:** the three senders of §2.2: the events server for
     events, every node for its own lifecycle and dependencies, and the admin
     as watchdog.
   - Or every node sends everything itself, with no central emitter.
   - Or only the central emitter.
6. **OIDs.**
   - **Recommended:** typed traps for the ~70 operational ones and one
     generic `fcpEventNotification` for every other event.
   - Or an OID per event type (183 and growing).
7. **Alarms.**
   - **Recommended:** raise/clear pairs with X.733 severities, damping and an
     active alarm table.
   - Or traps only, with no state.
8. **The agent.**
   - **Recommended:** a read-only agent per node, off by default (its
     `system` group, row and counters). The admin's agent answers for the
     whole cluster and its alarms.
   - Or traps only, no polling.
9. **New alarm sources (§2.4).**
   - **Recommended:** all of them, with platform defaults overridable per
     service kind. The log error burst is off by default.
   - Or only what the events say today.
10. **Tenants.**
    - **Recommended:** SNMP is the platform operator's, so platform and site
      destinations only. A tenant uses webhooks.
    - Or tenant destinations receiving their own tenant's traps.
11. **Sites.**
    - **Recommended:** a site's own destinations, set at the cloud and synced.
      The site's traps also reach the cloud's destinations through the link,
      when their filter includes sites.
    - Or sites send only to the cloud.
12. **USM algorithms.**
    - **Recommended:** SHA-256/384/512 and AES-128/192/256, plus SHA-1 for
      older managers; MD5 and DES refused.
    - Or SHA-2 only.
13. **The library.**
    - **Recommended:** `snmp2` for BER and USM if N0 proves it against
      `snmptrapd`, else `rasn-snmp` with our own USM.
    - Or our own encoder from the start.
