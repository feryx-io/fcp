# Configuration in the database

Asked 2026-12-04: every setting FCP reads from a TOML file is to be managed
from the admin, the TOML kept only to bootstrap, and the admin grown so that
a platform administrator can see and change the configuration of the whole
environment.

This document is what there is (§1), the model (§2), the API and the page
(§3, §4), sites (§5), what is left out (§6), the phases (§7) and the questions
(§8).

**Agreed 2026-12-04: every recommendation**, with one emphasis added. A
setting takes effect as soon as it is saved wherever that can be done, so
restarts are as few as they can be. The ones that need a restart say so in
the documentation, and the administrators are alerted when one is waiting
(§2.6). C0 first.

**Complete (v0.25.744–780):** C0–C10, §7.

## 1. What there is

### 1.1 The size of it

Fifteen binaries read a TOML file each. Five read-only surveys walked every
config struct, nested tables and arrays of tables included, and traced each
key to the code that reads it. The keys fall into four kinds:

- **Bootstrap**: what a process needs before it can reach the database, or
  to reach it: the database and Redis URLs, the node id, the master key or
  KMS settings, and the log level until then.
- **Per node**: true of one machine and not another: the advertised address,
  RTP port ranges, local directories, a GPU device, this machine's capacity,
  listeners and TLS file paths.
- **Platform**: one value for the whole deployment: feature behaviour,
  timers, limits, policies, provider endpoints.
- **Content**: things a tenant or the platform owns that have, or should
  have, a table of their own: trunks, queues, hunt groups, LCR routes,
  webhooks, push apps, speech providers.

| binaries | keys | bootstrap | per node | platform | content, or already in a table | never read |
|---|---|---|---|---|---|---|
| call manager | 375 | 32 | 33 | 217 | 91 | 10 |
| SBC, registrar, presence, media, TTS | 340 | 76 | 44 | 194 | 26 | 38 |
| conference, IVR, voicemail, WebRTC gateway | 323 + 40 × 3 | 83 | 65 | 80 | 95 | 9 |
| admin, API gateway, events, jobs, backup, link | 321 | 86 | 52 | 161 | 9 | 13 |

That is about 1,360 key instances. Several sections (`[b2bua]`, `[admission]`,
`[cdr]`, `[cluster]`, `[storage]`, `[[trunks]]`) are shared types counted once
per binary that embeds them. About seven in ten keys are platform settings that
have no business in a file on each node. About one in ten is bootstrap.

### 1.2 A store that already exists, and why it does not do this

FCP already has a "database primary, TOML seed" store:
- `fcp_core::config_store`, with tables `config_settings` (service, section,
  tenant `_system`, a JSON value, a version) and `config_audit_log`
  (migration 015). Migration 118 adds the seed.
- `reconcile_with_seed` merges the database row, the recorded seed and the
  file at each start: a key the file changed since the seed takes the
  file's value, otherwise the database's stands.
- `GET/PUT/DELETE /api/v1/config/:service/:section` edits it, and System ›
  System Settings is a JSON editor over it.

Eight binaries seed it: the call manager, SBC, voicemail, IVR, media,
events, conference and presence. Seven do not: the admin, the TTS server,
jobs, the WebRTC gateway, the registrar, the API gateway and the link.
`docs/HYBRID_CONTROL_PLANE.md` §1.1 already describes it as the direction
FCP was meant to take. It is half built, and parts of it are dangerous:

1. **One row for every node.** A section is one row per service, but per-node
   keys sit in those sections: RTP ranges, `public_ip`, every directory,
   `cluster.region`, the b2bua's sibling URIs, the presence server's Redis
   URL. The node that starts last rewrites the row, including its
   auto-detected address, so a second call manager can take the first one's
   public address. Only the conference server keeps its own values
   (`keep_host_settings`); the IVR and voicemail let the row override them.
2. **Secrets in plain text.** Values are stored after `${NAME}` and
   environment overrides are applied, so the row holds:
   - the AI key, the cluster secret and the HLS bucket's S3 keys;
   - the events and TTS tokens, and the webhook secrets;
   - the events server's database URL, password included.

   `config_audit_log` copies each of them again. `config_settings` is not a
   sealed column, and cannot become one: its id is not text.
3. **Changes are not applied.** Each binary polls every 10 s, and every poll
   but the call manager's only logs that the version changed. The call
   manager applies three keys. Everything else needs a restart, and nothing
   says so.
4. **Changes are missed.** The poll compares `MAX(version)`, but the version
   counts per row. An edit to a section whose version is below another
   section's is never noticed.
5. **The SBC ignores most of it.** The SBC builds admission, header
   manipulation, STIR/SHAKEN, SIPREC, NAT and the LCR quality tracker from
   the file before it reads the database. The rows for them change nothing,
   except `nat.rtp_port_start`, which the SIP handler then takes from the row
   while the media manager uses the file's: they disagree. `[cluster]` is
   written and never read.
6. **Reverted by a file watcher.** The conference server reloads `[conference]`
   from its file on a change, raw. That reverts what an administrator set and
   drops a join secret given only by environment.
7. **A value that cannot stick.** The call manager forces `pbx.enabled = true`
   back into the row at every start.
8. **Who changed it is whatever the browser says.** `updated_by` comes from the
   request body. Validation checks only that the value is a non-empty object.
9. **No schema.** The page infers a widget from each JSON value and keeps a
   hand-made list of enums by field name. It has no descriptions, does not
   mask secrets, and does not say what takes effect when.
10. **Silently dropped.** A row that no longer deserializes is ignored
    without a warning.

### 1.3 What already changes without a restart

Every setting that changes live today was built on its own:

- **Sign-in security** (`sign_in_security`): written to Redis and applied
  by every node's service beacon on its 5 s tick.
- **Log levels**: a Redis key per service, read on the same tick.
- **Email relays, the voicemail PIN policy, speech**: read from their tables
  on use, or with a 30 s cache.
- **Trunks and routing rules**: re-read on `system.config_changed` and every
  60 s.

Each has its own table, route, page and way down to sites (the heartbeat
answer carries sign-in security, the PIN policy and the platform relay).
They work, and the model below keeps them: they are the precedent it
generalises. The beacon tick, a Redis key read every 5 s, is the channel
that already reaches every process.

### 1.4 Other findings

- **38 + 13 + 10 + 9 keys are never read.** They include `media.codecs`
  everywhere, the registrar's `default/min/max_expires`, most of
  `[core.security]` in the SBC, and the TURN credentials the SBC parses and
  never passes on. Shipped example files still set several of them.
- **Values written more than once that must agree:**
  - the session signing keys in the admin and events files;
  - the public URL three times;
  - the call manager's URL twice;
  - `allow_private_targets` twice;
  - the SIP realm in a file and in the database.
- **Content kept in files:**
  - `[[trunks]]` in the call manager and SBC, beside the `trunks` table they
    model.
  - `[queue.queues.*]`, 39 keys, of which the database queue (`queue_configs`)
    maps 17.
  - Hunt groups, pickup groups, client matter codes and forced authorization
    codes, which are tenant data in a platform file.
  - LCR routes beside `lcr_routes`, and platform webhooks beside
    `webhook_endpoints`.
  - The DID routes of the IVR and voicemail, push apps, and TTS/STT
    providers beside `speech_accounts`.
- **Defaults that differ by whether a table is written:**
  - Writing any `[core.b2bua]` table gives the SBC plain B2BUA defaults in
    place of its own.
  - A `[presence]` table left out gives zeros, and a zero interval panics.
  - The SBC's admission defaults differ from every other binary's.
- **Environment overrides** are hand-written per binary (`FCP_<BIN>_*`, 5 to
  15 each) and are the deployment's real "pins": compose sets listeners,
  addresses and secret references through them.

## 2. The model

### 2.1 One catalog of settings

Every setting is declared once, in Rust, with what the admin needs to manage
it. The serde structs the binaries read stay the source of truth. They move
from the binaries into one library crate, `fcp-settings`, one module per
service: only two binaries have a library today, and the admin must
deserialize and validate another binary's settings. Each field gains:

- **a description** (one sentence, shown on the page);
- **scope**: `platform`, `service` (every node of a kind) or `node`;
- **apply**: `live` (taken without a restart), `restart`, or `bootstrap`
  (never in the database; see §2.3);
- **secret**: stored sealed, shown as set or not set, never returned;
- **constraints**: range, enum, format (address, CIDR, URL, duration).

`schemars` turns each section into a JSON Schema carrying these as `x-fcp-*`
annotations. The admin serves the whole catalog, and the page draws its forms
from it (§4).

Each service's existing `validate_config` moves with it, so the admin refuses
a value the service would refuse, with the service's own message, before
anything is saved.

A test walks every config struct of every binary and fails if any field is
missing a description, scope or apply mode. So "every single item" is
enforced by CI, not by a list kept by hand. The catalog is also rendered to
`docs/SETTINGS.md`, checked in and compared by CI as `docs/openapi.json` is.

### 2.2 Layers

The value a node runs with is resolved, from lowest to highest:

1. the code's default;
2. the **platform** value;
3. the **service** value (every node of that kind);
4. the **node** value (one node, by its id);
5. a **pin** from the node's bootstrap file or environment (§2.3).

A setting's scope limits the layers it may be set at:
- A `node` setting, such as an RTP range, may be set per service as a
  default and per node.
- A `platform` setting may not be set per node.

This replaces the one shared row. A call manager's address lives on its own
node row, and two call managers never overwrite each other.

The page shows every value with its source: "default", "platform", "call
managers", "cm-2", or "pinned by FCP_CALL_MANAGER_PUBLIC_IP on cm-2". A
value set at a layer that a pin overrides is shown as overridden.

### 2.3 Bootstrap and pins

A process cannot read its settings from a database it has not reached. So a
small set stays outside the database: the bootstrap, given by file or
environment as today, and read before anything else.

- the database URL (and the read replica's), and the Redis URL;
- the node id, and the service kind it is;
- the master key or KMS settings (`docs/KEY_MANAGEMENT.md`);
- the admin's URL and the service token used to fetch settings (§2.5);
- the log level and format until settings arrive.

Everything else is in the database. That includes listeners, ports and TLS
paths, which are `node` settings with `apply = restart` (Q1). Any setting may
also be pinned by the bootstrap file or environment. A pin always wins, and
the page shows that it does. That is how a container fixes its listener,
how compose keeps injecting addresses, and how an operator gets back in
after locking themselves out (§2.8). The existing `FCP_<BIN>_*` overrides
become pins and keep their names.

### 2.4 Storage

- **`settings`** holds one row per key:
  - (`layer`: platform | service | node, `target`: the kind or node id, or
    empty for platform, `key`, e.g. `call-manager.b2bua.session_timer.enabled`);
  - a JSON `value`, or a sealed one for a secret;
  - `version`, from one global sequence, so "has anything changed since N" is
    a single comparison and nothing can be missed (§1.2, item 4);
  - `updated_by` (the signed-in actor, never the request body), `updated_at`.

  A row per key, rather than per section, gives three things:
  - two people editing different keys of a section do not collide;
  - the history says which key changed;
  - a secret can be sealed in its own row.
- **`settings_history`** keeps every change: old and new values, with a
  secret's never written, only "changed"; the actor; the request id; and a
  change id that groups the keys saved together. Revert works by change.
- **Sealed secrets** use the ring there is (`docs/ENCRYPTION.md`). A secret
  value may also be a `gcp-sm://` or `aws-sm://` reference, resolved where it
  is used, as K5's references are.
- **What a node is running.** Nodes report the version they have applied,
  and the restart-only keys still waiting, on the beacon they already send.
  So the page can say which nodes are behind and why.

`config_settings` and `config_audit_log` are imported into these tables
(§2.7) and dropped a release later.

**As built (C2a, migration 185):**
- **Keys.** A row's `key` is the catalog's key within its service, as the
  service's file writes it (`b2bua.session_timer.enabled`), and its
  `service` column names the kind: empty for the platform, the kind for the
  service and node layers. The unique key is (`layer`, `target`, `service`,
  `key`). A fully qualified key (`call-manager.b2bua…`) was not used,
  because a platform setting is not any one service's.
- **A platform key across services.** Twelve platform keys appear under
  the same name in several services' files (`events.auth_token` and
  `events.server_url` in six, `service.default_tenant_id` in seven,
  `b2bua.cloud_edge_uri` in four, the realm in two). A platform row names
  no service: it applies to every service whose catalog has that key as a
  platform setting, so it is written once. The value must type-check and
  validate in each of them. A section embedded under another path (the
  SBC's `[core.b2bua]` beside the call manager's `[b2bua]`) is a different
  key; folding such duplicates is §2.10's work (C8).
- **Scope and layer.** `platform` keys are set at the platform layer only.
  `service` keys are set at the service layer only: at the platform layer
  they would mean every kind sharing the name, which `service` does not
  say. `node` keys are set per service, as the kind's default, and per
  node.
- **Lists of tables** (`[[webrtc.turn_servers]]`) are stored whole under the
  key that holds them, secret if any entry's field is, restart if any is.
- **Refused:** bootstrap, never-read and content keys, an entry of a list,
  and a key the catalog lacks, each with why.
- **Values.** `value` JSONB for a plain value; for a secret, `sealed` (its
  JSON text, sealed with the ring) or `reference` (a `gcp-sm://` or
  `aws-sm://` reference, given instead of a value). `id` is text, so the
  re-encrypt pass reaches `settings.sealed`.
- **One sequence.** A change takes one number from `settings_version_seq`:
  the `version` of every row it writes and the `change_id` of its history.
  The store's version is `MAX(change_id)`, so a removal counts too.
- **History** keeps old and new values, `old_set`/`new_set`, the actor, the
  request id and the change a revert undid; a secret's values are never
  written (a check constraint holds it).
- **Not journaled** for sites (Q10).
- **Validation.** Each value is checked against its key's JSON Schema. Then
  every service the change touches is resolved, for the kind and for each
  node with values of its own, from the code's defaults and the store's
  layers, deserialized into the service's struct and put through its
  startup checks (`validate_config`; the SBC's only warn and the events
  server's live in the binary, so theirs are deserialized only). The store
  holds no bootstrap keys and no pins, so a configuration resolved from it
  alone may be refused already (the backup service lacks its database URL,
  the TTS server its providers). A change is refused when it makes a
  refusal, or a different one. A refusal the store already had is not
  counted against it. Until pins are known (C3), a check that needs a value
  a node pins is met only by storing it. For example, any `[api]` key of
  the admin's needs `api.auth_token` in the store, since the admin refuses
  `[api]` with auth on and no token.

### 2.5 Delivery

1. A save writes the rows and bumps the global version. It publishes
   `fcp:settings:version` in Redis and `system.settings_changed` on the event
   bus.
2. Every process checks the version on its beacon tick (5 s). On a change it
   fetches its resolved settings, its node's and kind's, from the admin:
   `GET /internal/v1/settings?node=<id>&since=<version>`.
   - The fetch is authenticated by the service token. The admin opens the
     sealed secrets the node needs, and only those.
   - One path serves every binary, including the four with no database (the
     WebRTC gateway, the API gateway, and the TTS server and link as
     configured). Validation and sealing stay in one place.
3. The process applies what changed:
   - **Live** keys are applied at once. Each section a component reads
     becomes a `Settings<T>` handle (a `tokio::sync::watch`), and the
     component reads the current value per call or rebuilds what it must:
     a rate limiter, a header-rule engine, a cache.
   - **Restart** keys are recorded as pending, and the beacon reports them.
4. **Last known good.** A process keeps the settings it last applied in a
   file beside its state (mode 600; secrets in it as its TOML holds them
   today). At start it uses that file if the admin cannot be reached, says
   so in its log and on its beacon, and fetches when the admin comes back.
   - A fresh node with neither the admin nor a cache refuses to start, naming
     what it could not reach.
   - The admin is not on the call path: a running node never needs it.

**As built (C3a).**
- **The version.** Every save, import, revert and removal through the API
  ends in `announce`, which publishes `system.settings_changed` and writes
  the store's version to `fcp:settings:version` (`fcp_cluster::settings`,
  through the admin's `[cluster]` Redis). The admin also compares the two
  every 5 s and writes the version when they differ, so a change saved by
  another admin, by `--import-settings` or `--reset-setting`, or while
  Redis was away reaches the nodes too.
- **The token.** A new bootstrap secret on the admin, `[settings]
  node_token` (`FCP_ADMIN_SETTINGS_NODE_TOKEN`). Nodes carry `[settings]
  admin_url`, `token` and `cache_file`, all bootstrap
  (`fcp_settings::delivery::NodeSettingsSection`; the registrar's
  environment: `FCP_REGISTRAR_SETTINGS_ADMIN_URL`,
  `FCP_REGISTRAR_SETTINGS_TOKEN`). One token for every node, not one per
  node (§6 leaves per-pair tokens for later). Without `node_token` the
  internal routes answer 404.
- **The fetch.** `GET /internal/v1/settings?node=&service=&since=` on the
  admin, beside `/internal/voicemail/...` outside `/api/v1`: not in the
  route table, the OpenAPI document or the audit. It answers
  `fcp_settings::delivery::Delivery`: the version (read before the rows,
  so a change saved meanwhile is fetched again, never missed), the kind's
  store keys resolved for the node with their secrets opened (only the
  kind's keys are resolved, so only the secrets it reads leave the admin),
  each key's source, and whether the node's file was imported; `304` when
  `since` is the version.
- **The import.** `POST /internal/v1/settings/import` with `{node, service,
  toml}`: C2b's import of a service's file for that node
  (`ImportSource::NodeFile`), lenient (what a service would refuse is left
  out and named), recorded under the `once` name `node-file:<kind>:<node>`,
  so a node's file is imported once ever; by `node <id>` in the history.
  A key that becomes a store key later (it was bootstrap or never read
  when the node imported) is listed in `fcp_settings::promoted` with the
  release that made it one: the node keeps its file's value until the
  release is recorded under `node-promoted:<kind>:<node>:<release>`, asks
  for the import again, and only those keys are imported (v0.25.813).
  `crates/fcp-settings/file_keys.txt` keeps every key ever read from a
  node's file, lines only added; the catalog test
  `a_key_the_store_takes_from_a_nodes_file_is_promoted` fails a store key
  found there that `PROMOTED` does not list (v0.25.817).
- **The node** (`fcp_settings::client::SettingsClient<T>`). At start: the
  file read as the binary reads it (`${NAME}` expanded, references
  fetched), the import unless its cache says it was done, the fetch, then
  `fcp_settings::delivery::compose`: the store's values, the file's
  bootstrap and content keys, the file's store keys only until the import
  and a `${NAME}` value always (a pin), then the binary's pins. The result
  is deserialized and put through the binary's `validate_config`. On each
  beacon tick the version on Redis is handed to the client
  (`ServiceBeacon::settings`, `fcp_cluster::SettingsBeacon`); when it moved
  it fetches with `since`, and without a Redis it asks every 60 s (every 5 s
  while the admin is not answering). A fetched configuration takes the
  `live` keys as they are and every `restart` key as the process started
  with it (`hold_restart`); one the binary would refuse is not applied and
  the error is on the beacon. Components read `Settings<S>` handles
  (`client.section(|c| …)`, a `tokio::sync::watch` told only when that part
  changes) or the whole configuration's watch (`subscribe`).
- **Last known good.** The admin's answer as fetched (not the composed
  configuration: the file and pins are laid over it again at each start),
  JSON, mode 600, at `[settings] cache_file`, else `<node id>.settings.json`
  beside the configuration file, else in the working directory. Written
  after each applied fetch. A fresh node with neither refuses to start
  naming the admin's URL and the cache's path. `FCP_SETTINGS=bootstrap-only`
  runs on the file and defaults. A node without `[settings] admin_url` runs
  on its file alone, as before C3, and reports no settings on its beacon.
- **The beacon** carries `settings` (`fcp_core::service_health::SettingsStatus`):
  the version applied, `source` (`admin`, `last_known_good`,
  `bootstrap_only`), `pending_restart`, `drift`, `pins`, `imported` and the
  last `error`. C3b surfaces them in the admin.
- **Drift and pins.** Once the node's file is imported, a store key the
  file still sets is drift: not applied (the store's value is, else the
  default), logged at start, on the beacon, and listed by `--check-config`
  as "store keys in the file". The start that imports the file already
  reports them, so the operator knows what to remove. A pin is a value
  from the binary's command line or `FCP_<BIN>_*` environment (and a file
  value naming `${NAME}`): it always wins and is never pending.
- **The registrar** reads every non-bootstrap key through the client
  (`Service::reads_store`). Live: the operator token (read per request),
  the realm, `digest_uri_check`, the default tenant and `[push]`'s platform
  keys (the registrar is made again), `auth_enabled` (switched in place),
  `[admission]` (`AdmissionController::update_config`), `trusted_sources`
  (the exemptions installed again), the authentication block limits
  (`AuthBlockControl::configure`, which keeps the blocks there are) and
  `drain_wait_secs` (`Drain::set_wait_secs`). Two keys were marked live
  and are not, and are now `restart`: `sip.max_messages_per_source`
  (siphon-rs sets its limiter once) and `storage.max_replica_lag_secs`
  (the replica is set up with it). Everything it binds stays `restart`.
- **Left for C3b:** `GET /nodes/{id}` with the beacon's pending restarts
  and drift, `system.restart_pending`/`restart_completed`, the
  `fcp_settings_restart_pending` metric, drain and restart
  (`POST /nodes/{id}/restart`), telling a second admin before a lifeline
  change, and the page's "use the file's value". (C3b did the first four,
  §2.6; the second admin is left for C8, §2.8; the page's are C4's.)

### 2.6 Restarts: as few as possible, and never silent

**Live by default.** Every setting is `live` unless the component that reads
it cannot be rebuilt in place. Nothing is marked `restart` for convenience:
- Limits, timers, policies, rules, feature switches, provider endpoints and
  credentials are applied at once. The component reads the current value per
  call, or rebuilds what holds it: a rate limiter, a rule engine, a client, a
  cache.
- `restart` is kept for what a running process cannot change under itself: a
  socket it has bound, a listener's TLS identity, a pool's size, a device or
  a thread count it started with. The catalog's description of each says why
  (§2.1).
- C5–C8 convert each binary's startup-only reads into live ones as it moves,
  and each phase lists what stays restart-only.

**Documented.** `docs/SETTINGS.md`, generated from the catalog, marks every
restart-only setting and gives its reason. The page shows the same mark
beside the field, and the save dialog lists which nodes will need a restart
before the change is confirmed.

**Alerted.** When a saved change leaves a node with a restart pending:
- the page shows a banner on every System page, listing the nodes and the
  settings waiting;
- the admin raises `system.restart_pending` once per change and node. It is
  an event, so notifications and webhooks can carry it to the operators, and
  `system.restart_completed` follows when the node comes back on the new
  settings;
- `fcp_settings_restart_pending{service,node}` is on the admin's `/metrics`,
  for an alert rule;
- the node's beacon and System › Services show it.

**Restarting.** A change to a restart key leaves those nodes "restart
pending", listed by the page. **Drain and restart** (Q7) asks a node to drain, using the drain
every binary already has (`docs/CAPACITY_AND_SURVIVABILITY.md`), and then exit
0. Its supervisor (compose's `restart: unless-stopped`, systemd, Kubernetes)
starts it again on the new settings. Several nodes are done one at a time,
each waited for healthy, as the runbook's rolling restart says. A node with
no supervisor is told to the operator, not exited.

**As built (C3b).**
- **What the admin sees.** No new column: the admin's record of services
  (`service_instances.last`) already keeps each node's last beacon, and
  with it `settings` (C3a's `SettingsStatus`), after the node has gone.
  `GET /system/settings/nodes/{id}` reads it (`SettingsStore::known_node`)
  and `/system/services` shows it in brief (`settings`: version, source,
  `behind`, the keys waiting, counts of drift and pins, the error; and
  `restarting`). `behind` is the node's version against the store's; a
  site's nodes are never `behind` the cloud's store.
- **Alerts.** The admin's service sweep compares each beacon with the one
  it kept (`fcp-admin/src/services.rs`, `restart_change`):
  - `system.restart_pending` when a node reports a key waiting that it had
    not reported (`keys`: all waiting, `new_keys`: this change's). The
    same keys still waiting are not said again, so a second change to a
    key already waiting is not told twice; a change that clears the wait
    without a restart (a revert) says nothing.
  - `system.restart_completed` when a new process of a node (another
    `started_at`) that had keys waiting, or was asked to restart, serves
    with none waiting; `requested` says which.
  - `fcp_settings_restart_pending{service,node,site}` and
    `fcp_settings_drift{service,node,site}` on the admin's `/metrics`: the
    number of keys, for every node that is up and reads the store.
- **Drain and restart.** `POST /system/settings/nodes/{id}/restart`
  (`system_config`, a platform administrator, audited with the node, its
  kind and the keys waiting) answers 202. The admin holds the node's kind in
  Redis (`fcp:settings:restarting:<kind>`, `SET NX`, 15 minutes at most)
  and leaves the node a request (`fcp:settings:restart:<id>`, two
  minutes). Every service beacon takes its request on its tick (`GETDEL`,
  so once), says `restarting` (`ServiceState::Restarting`, and
  `ServiceRecord.restarting` still on its last word, `stopping`), and
  signals its own process SIGTERM (`fcp_cluster::restart_by_sigterm`;
  `ServiceBeacon::on_restart` replaces it). Every binary with a beacon
  already takes SIGTERM as its shutdown, draining with its own drain, and
  returns from `main`: it exits 0. A request older than the process (left
  for the one before it) is ignored. The sweep lets the kind go when a
  newer process of the node serves (`fcp_cluster::settings::finish_restarts`),
  so the next node of the kind may be asked; a node that never comes back
  holds its kind for the 15 minutes. Refused: 404 for a node the admin has
  never seen, 409 for one that is down or already leaving, 409 naming the
  node while another of its kind restarts, 503 without Redis.
- **No supervisor.** A node cannot tell whether something will start it
  again, so it is not told to the operator as planned: it exits. The route
  is for deployments under a supervisor (all of the shipped ones); the
  documents say so.
- Proved by `fcp-registrar/tests/settings.rs`
  (`a_node_asked_to_restart_drains_exits_and_comes_back_on_its_settings`:
  pending on the node, the list, the metric and the event once; 404, 202,
  409 while it restarts and while it is down; exit 0; back on the new
  `sip.tcp_bind`, `system.restart_completed`; the kind let go),
  `fcp-cluster/tests/services.rs` (the request taken once, the hold) and
  `fcp-api-core`'s `a_node_shows_what_it_runs_on_and_is_asked_to_restart`.
- The page's banner and Restart button are C4's.

### 2.7 From TOML to the database

**On first start** after the upgrade, a node imports its file. Each value
that differs from the default goes to:
- the platform layer if the setting is platform-scoped and no other node has
  set it;
- otherwise its kind's or its node's layer.

What other nodes imported is compared, and where they disagree:
- per-node settings go per node;
- platform settings take the first value, and the conflict is listed on the
  page for the administrator to settle.

`config_settings` rows are imported the same way. Their per-node keys are
re-read from each node's own file, not from the shared row.

**After the import** the file holds bootstrap and pins only (Q2):
- A key the file still sets that is not bootstrap is reported as drift: on
  the node's log, its beacon and the page. It is not applied. The page offers
  "use the file's value" and "remove it from the file". Removing it is the
  operator's edit, made by hand.
- `fcp-admin --export-settings` writes the whole configuration as TOML, and
  `--import-settings <file>` loads one through the same validation. This is
  for a new deployment, a lab, or keeping the configuration in git.

The shipped compose files and examples shrink to bootstrap. Each binary's
`--check-config` reports bootstrap, pins and drift.

**As built (C2b, migration 186).** The rules are `fcp_settings::import`,
pure; the admin saves what they come to.
- **What is taken.** Every key the store takes that a document sets to
  something other than the code's default (the service's struct
  deserialized from an empty file, else the key's schema default). A list
  of tables is taken whole. Left out and reported, each with why:
  bootstrap, never-read and content keys (content stays in files until
  C9), a key the catalog lacks, and a value naming `${NAME}`: the node
  resolves that, so it stays the node's own (a pin, C3). A secret is
  sealed, or kept as a reference when it is a `gcp-sm://` or `aws-sm://`
  one. A value its schema refuses is invalid.
- **Where it goes.** A platform key to the platform layer, a service key
  to its kind's, either only when nothing is there: a different value
  there stands and the disagreement is a conflict. A node key goes to the
  node's own layer when the file is a named node's, written over what the
  node had (it is that node's file); for a kind's file with no node it is
  the kind's default, by the service rule. A secret's conflict holds no
  values, only that they differ.
- **`config_settings`.** Each `_system` row is its section of its kind's
  file by the sections the binaries load (`CONFIG_SECTIONS`: the SBC's
  are under `core.`, the presence server's `webhook` is `webhooks`, the
  events server's service is `events-server`). Its node keys, by the
  catalog's scope, are never taken: C0 kept each node's own out of the
  shared row, and they come from each node's file. Rows are read by
  service and section, so where two disagree on a platform key
  (`events.server_url`) the first in that order stands. A tenant's rows
  and sections no service reads are reported and left.
- **Conflicts** are `settings_conflicts`: the key's address, whether it is
  a secret, the value kept, every value seen with its source and node
  (never a secret's, a check constraint holds it), open or settled. One
  open conflict per key: a value seen again is added to it once. Settled
  by `keep`, or by a value saved as a change.
- **Imports** are `settings_imports`: source, kind and node, the change,
  the actor and a report of what was written and left out. Each import is
  one change in `settings_history`; through the API it is audited and
  announced as `system.settings_changed`.
- **Who imports.** The admin imports `config_settings` itself, once: at
  its start, the first time `_system` rows are there (recorded under the
  `once` name `config_settings`, so a second admin or start does not;
  until there are rows, each start looks again, since an admin may start
  before its nodes have seeded). It is the upgrade's step, and needs no
  one to remember a route. It is lenient: values a service would refuse
  are left out by group (the platform's, then each kind's) and named in
  the record. `POST /import` with `from = config_settings` reads the rows
  again on demand, strictly. Each node's import of its own file at its
  first start is delivery's (C3): until then nodes do not reach the
  store, and an operator imports a node's file with `POST /import` (`kind`
  and `node`) or `--import-settings`.
- **An export** is one TOML document with a table per layer:
  `[platform]`, `[service.<kind>]`, `[node.<kind>.<node>]`, each with its
  keys nested as a file nests them, `[export] version`, and `[unset]`
  naming keys set to none (TOML has no null). A secret given as a
  reference is written as it; a sealed one only with `?secrets=include`
  (or `--include-secrets`), else it is left out and named in the header.
  Imported back (`POST /import` without a `kind`), it sets what it says,
  layer by layer, with no first-come rule; what it leaves out is kept, so
  an import never removes.
- **Checks.** Through the API and the command line an import is strict:
  an invalid value or a refusal by a service's own checks refuses it all.
  The admin's lifelines are written only when the import confirms them
  (`confirm_lifelines`, `--confirm-lifelines`); otherwise they are left
  out and named.

### 2.8 Safety

- **Validation before saving.** The admin deserializes the resolved result
  into the service's own struct and runs its `validate_config`. It refuses
  with the service's message and the key. Cross-service checks are added
  where the survey found values that must agree.
- **A change that would cut the admin off,** such as its listener, auth or
  TLS settings, needs the value typed back. It applies only on the next
  restart of that admin, and a second admin, where there is one, is told
  first.

  As built (C2a): the admin's lifelines are `api.bind_address`,
  `api.auth_enabled`, `api.auth_token`, `api.session.signing_key` and
  `api.session.previous_signing_keys` (`fcp_settings::store::ADMIN_LIFELINES`;
  the admin has no TLS listener of its own, since TLS ends at the proxy). A
  write to one needs `confirm` equal to the value, or the reference, and a
  removal needs `confirm` equal to the key. Telling a second admin first
  comes with delivery (C3).

  As built (C3b): not done, and left for C8. No admin reads the settings
  store yet: an admin's own keys come from its file until C8 moves the
  admin onto it, so a saved lifeline changes no admin, at its next start or
  otherwise, and there is nothing to tell a second admin before. When the
  admin reads the store (C8), it gets C3a's client like every node; a
  lifeline change then waits as a restart key on every admin, and the first
  admin asked to restart is the one the operator is not using.

  As built (C8b): so it does — see C8b in §7.
- **Recovery without the page.**
  - `fcp-admin --reset-setting <key> [--node <id>]` removes a row while the
    admin is down. As built (C2b): `--reset-setting <key>` removes the
    platform's value, with `--service <kind>` the kind's, with `--node
    <id>` the node's (its kind from `--service` or its rows). It is a
    change in the history by `fcp-admin --reset-setting`, asks for no
    confirmation and does not consult the catalog, so a key a later
    release no longer has can still be removed.
  - `FCP_SETTINGS=bootstrap-only` starts a node on its file and defaults
    alone, ignoring the database. Then fix it from the page.
- **History and revert,** by key or by change (§2.4).
- **Every change audited.** Each save writes an `admin_audit_log` row through
  the existing middleware, with `AuditDetail` naming the keys and never a
  secret.

### 2.9 Content gets its own tables

Settings are values. Things a tenant or the platform owns, lists that grow
and are edited one at a time, go to their own tables and pages, as trunks
and routing rules did:

| in files today | goes to |
|---|---|
| `[[trunks]]` (call manager, SBC, conference, IVR, voicemail) | `trunks`: platform trunks (`tenant_id` NULL) exist since P2a; the import moves them, and every component then builds from the table, header rules, STIR, credentials and health checks included |
| | As built (C9a): so it does — see C9a in §7 |
| `[queue.queues.*]` | `queue_configs`, gaining the 22 fields it lacks (schedules, DTMF exits, weights, prompts, campaigns, overflow list) |
| | As built (C9b): in one `options` column — see C9b in §7 |
| `[pbx.hunt_groups]`, `[pbx.pickup_groups]` | tables per tenant, with pages |
| | As built (C9c1): `hunt_groups` and `pickup_groups` — see C9c1 in §7 |
| `[pbx.cmc]`, `[pbx.fac]` | tables per tenant, with pages |
| | As built (C9c2): `account_code_policies`, `client_matter_codes`, `authorization_codes` (sealed), and asked for on calls for the first time — see C9c2 in §7 |
| `[core.lcr] routes` | `lcr_routes` (exists, per tenant), with platform rows |
| | As built (C9f1): the platform's rows of `lcr_routes` (no tenant), naming platform trunks — see C9f1 in §7 |
| `[core.header_manipulation] rules` | a `header_rules` table named by trunks |
| | As built (C9d1): the platform's `header_rules`, for the SBC and the call manager alike — see C9d1 in §7 |
| `[core.security] signaling_acl`, `[security] acl` | `sip_source_rules` (sign-in security's allow/deny rules) |
| | As built (C9d2): access rules — rows of `sip_source_rules` naming their service, apart from the sign-in rules — see C9d2 in §7 |
| `[core.siprec] servers`, `rules` | a `siprec` table |
| | As built (C9d3): the platform's `siprec` rows, servers and rules; the policy stays each SBC's — see C9d3 in §7 |
| `[events] webhooks` | `webhook_endpoints`, as platform endpoints |
| | As built (C9f1): the platform's rows of `webhook_endpoints`, posted to by every call manager — see C9f1 in §7 |
| `[push] apns`, `fcm`, `relay` | a `push_apps` table, keys sealed |
| | As built (C9e): so it is, the key files read by the node for the move — see C9e in §7 |
| `[[tts.providers]]`, `[stt.providers]` | `speech_accounts` as platform rows, the shape they already have |
| | As built (C9e): rows without a tenant, a `purpose` each, read at the TTS server's start — see C9e in §7 |
| `[flows] routes`, `[voicemail] routes` | numbers' destinations, which phone numbers already have |
| | As built (C9f2): each number in `phone_numbers` (made when there is none) with a line binding — `ivr` naming the flow, `voicemail` owned by the mailbox's owner — read by the IVR and the voicemail server — see C9f2 in §7 |
| the gateway's `[e911]` lists | the tenant's `emergency_configs` |
| | As built (C9f2): every tenant's `emergency_configs` together with the defaults, handed to the gateway by the admin; the move checks the file's entries are held and writes nothing — see C9f2 in §7 |

### 2.10 Cleaning up as each section moves

- **Keys never read:** accepted with a warning for one release, then refused.
- **Duplicates:**
  - the session signing keys become one sealed platform secret, read by the
    admin and events servers;
  - the public URL becomes one platform setting;
  - the realm stays only in the database: the platform's
    `registrar.realm`, which the admin follows without `[sip] realm`
    (C5). A call manager on its file alone tells the admin nothing, so
    there the admin's `[sip] realm` is set.
- **Inter-service URLs** (the admin to call managers, conference, backup and
  TTS, and the events server to the call manager) become platform settings
  first. Discovering them from the service registry, which already carries
  each node's HTTP address, is §6.
- **Defaults that depend on whether a table is written** become plain
  per-field defaults.

## 3. The API

Under `/api/v1/system/settings`, platform administrators only
(`system_config`):

| route | does |
|---|---|
| `GET /schema` | the catalog: every section's JSON Schema with scope, apply, secret, description |
| `GET /` | effective settings by service kind, each key with value (secrets as set/unset), source layer, and pinned or drifting nodes |
| `GET /nodes/{id}` | one node's resolved settings, applied version, pending restart keys, drift |
| `PUT /` | a change set: `[{layer, target, key, value}]`, validated as a whole, saved as one change |
| `POST /validate` | the same, saving nothing; also says which nodes need a restart |
| `DELETE /{layer}/{target}/{key}` | back to the layer below |
| `GET /history` | changes, paged; `GET /history/{change}` its keys |
| `POST /history/{change}/revert` | a new change that undoes it |
| `GET /export`, `POST /import` | the whole configuration as TOML, through validation |
| `POST /nodes/{id}/restart` | drain and restart (Q7) |
| `GET /conflicts` | import disagreements to settle (§2.7) |

`/api/v1/config/*` stays, reading and writing through the new tables, for one
release, then goes. The internal fetch (`/internal/v1/settings`) is on the
admin, behind the service token.

**As built (C2a).** Every route is in `route_permissions::ROUTES` under
`system_config`, and each handler also requires a platform administrator.
Every save is audited with the change's number and keys, never a value,
and publishes `system.settings_changed`.
- A change's item is `{layer, target?, service?, key, value | reference |
  remove, confirm?}`. For a node, `service` may be left out when the admin
  has seen the node (`service_instances`) or the node already has values.
- `PUT /` and `POST /validate` name the known nodes a restart-only key
  concerns. These are the nodes of its kind, or the one node, that the
  admin has seen. Pending restarts and drift per node come with delivery
  (C3), and `GET /nodes/{id}` leaves them out until then.
- `GET /` and `GET /schema` take `?service=` for one kind.
- `DELETE /{layer}/{target}/{key}` is three routes, since a platform value
  has no target and a key has dots:
  - `DELETE /platform/{key}`;
  - `DELETE /service/{kind}/{key}`;
  - `DELETE /node/{node}/{key}`, where the node's id names its kind, since a
    node runs one.

  A removal of a key not set is 404.
- `POST /history/{change}/revert` writes each key back as it was before the
  change. A secret's old value is never kept, so a change that wrote one
  is refused (409) unless `skip_secrets` leaves the secrets as they are.
  Any lifelines it touches are named in `confirm`.
- `GET /export`, `POST /import` and `GET /conflicts` are C2b's.
  `POST /nodes/{id}/restart` is C3's.

**As built (C3b).**
- `GET /nodes/{id}` adds `up`, `state` (the last beacon's), `restarting`
  and `applied`: `{version, source, behind, pending_restart, drift, pins,
  imported, error, seen_at}` from the node's last beacon, kept after it has
  gone; `applied` is null for a node never seen or still on its file alone.
- `POST /nodes/{id}/restart` answers 202 `{node, kind, pending_restart,
  status: "requested"}`; see §2.6's as built for what follows and what is
  refused.
- `/system/services` and `/system/services/{id}` add `settings` (in
  brief) and `restarting`; the summary counts `restarting` as needing
  attention.

**As built (C2b).**
- `GET /export` answers `application/toml` (§2.7's layered document);
  `?secrets=include` writes sealed secrets. It is audited as every export
  is, with whether secrets were included, never a value.
- `POST /import` takes `{toml, kind?, node?, dry_run?, confirm_lifelines?}`
  (a service's file with `kind`, an export without), or `{from:
  "config_settings"}`. It answers what was written (secrets as sealed),
  unchanged, left out with why, the conflicts, the known nodes a
  restart-only key concerns, and the change. A dry run saves nothing.
- `GET /conflicts?status=open|settled|all` (open by default), paged;
  `POST /conflicts/{id}/settle` with `{keep: true}`, or `{value}` /
  `{reference}` (and `confirm` for a lifeline) saved as a change checked
  as any is; a settled conflict is 409.
- **`/api/v1/config` through the settings**, for one release. A `_system`
  section a service reads (`CONFIG_SECTIONS`) is its key in the kind's
  file:
  - **read**: the row, with what the settings resolve to for the kind laid
    over it, secrets never; a section the settings hold and no row is
    made from them;
  - **written**: each key of the section that differs from the value in
    force is saved as one settings change at its scope's layer (a platform
    key at the platform's, any other at the kind's), checked as any change
    is, so a value a service refuses is refused (400). A key the section
    leaves out that the kind's layer holds is removed (a secret never).
    Then the row is written as before, because the nodes read
    `config_settings` until they move to the store: writing only the new
    tables would have stopped an edit reaching any node;
  - **deleted**: the kind's values under the section removed as a change,
    and the row;
  - **validated**: the settings' checks added to the old ones.

  What does not map, and stays on `config_settings` alone: a tenant's rows
  (settings have no tenant layer, and no service reads them), sections no
  service reads, and keys in a section that are not settings (content,
  never read). `/config/audit` stays `config_audit_log`: the settings'
  history is by key and change, and the routes still write the old log.
  A section edit can set a platform value, which then applies to every
  service that has the key (`events.server_url`); it is only written when
  it differs from the value in force, so a section read and written back
  changes nothing.

## 4. The page

**System › Configuration** replaces System Settings:

- **By service:** call managers, SBCs, conference, and the rest, each
  section a form drawn from the schema. Each field has:
  - its description, its effective value and where it comes from;
  - a "live" or "restart" mark, and per-node values where its scope allows;
  - for a secret, "set" or "not set" with Replace.
- **By node:** a node's settings, which ones are its own, its pins, its
  drift, its applied version and its pending restarts.
- **Save** shows the change as a diff, and which nodes will take it live or
  need a restart, before confirming.
- **History,** with revert by change.
- **Restart needed:** the nodes that are behind, with drain-and-restart one
  at a time.
- **Search** across every key and description, since there are hundreds.
- **Import and export.**

The existing pages stay where they are and keep their own tables: Sign-in
security, Email, Encryption, Backups, Speech and the rest.

**As built (C4, v0.25.755).** `/admin/configuration`, platform administrators
only, in place of System Settings (removed with its store and the `config`
endpoints only it called; `/admin/system-settings` redirects). The page is
`crates/fcp-admin-ui/ui/src/pages/ConfigurationPage.tsx` with its parts in
`src/components/configuration/` and the schema-to-control rules in
`src/lib/settingsForm.ts`.
- **By service:** the kinds in a list; a kind's keys grouped by their first
  part (`[sip]`, `[admission]`), each section folded until opened. A
  control per key from its JSON Schema (`$ref`s followed; a switch, a
  number, text, a select for an enum, one line per entry for a list of
  strings, JSON for anything else and for lists of tables; empty is none
  where the schema allows it). A platform key is edited at the platform, a
  service or node key at the kind; a node key also lists the nodes with
  values of their own and offers "Set on a node" for the kind's known
  nodes. The value in effect says where it comes from (default, platform,
  the kind, the node). A secret shows set or not set and its reference;
  Set/Replace takes a value in a password field or a `gcp-sm://`/`aws-sm://`
  reference. Remove stages a removal at that layer. A kind whose binary
  does not read the store yet says every change waits for its next start.
- **Kept outside the store:** the schema now lists each kind's bootstrap,
  never-read and content keys (`ServiceSchemaView.not_stored`: key,
  description, mode, why; `fcp_settings::store::not_stored`), shown
  read-only under each kind and found by search.
- **Search** covers every key and description of every kind, the stored
  keys editable in place.
- **Save** collects every staged change on the page into one change: a diff
  (where, key, was, becomes; a secret as "replaced (hidden)"), `POST
  /validate`'s problems, the nodes that need a restart (its `restart`), the
  running nodes that take it live, those whose service still reads its file.
  Lifelines are marked on the schema (`SettingKeyView.lifeline`) and the
  dialog asks for each value typed back (a removal, the key) before Save is
  enabled.
- **By node:** the nodes `/system/services` lists (the platform's own); a
  node's state, applied version and source, behind, its file imported or
  not, its last error, pending restarts with **Drain and restart** (a
  confirming dialog; 409 and 503 shown as the API words them), drift,
  pins, and its settings: node settings editable as its own, the rest
  read-only naming where they are set, pinned and drifting keys marked.
  "Use the file's value" is not offered: a beacon carries the drifting
  keys' names, not their values, so the page says to remove them from the
  file by hand, or set the value here.
- **History:** changes paged, each opened to its keys (a secret's values
  never), Revert by change: secrets left as they are only with "revert the
  rest", lifelines typed back by key.
- **Import and export:** Download (with sealed secrets only when ticked);
  a document pasted or chosen, as an export or a kind's file (for the kind
  or one node), checked dry, then imported, the result shown (written,
  unchanged, left out with why, conflicts, restarts); lifelines only when
  ticked. **Conflicts** (open, settled, all): keep the value in force, use a
  value seen, or set a new secret.
- **Restart needed:** a banner on every System page while any of the
  platform's running nodes reports keys waiting, naming each node and its
  keys and linking to it under By node (`components/RestartBanner.tsx`).
- Proved by `e2e/configuration.spec.ts`, run by
  `crates/fcp-admin/tests/ui.rs`, which keeps a serving registrar
  (`ui-reg-1`) whose beacon reports a restart waiting, drift and a pin.

 The content of §2.9
gets pages beside the ones there are (Trunks, Queues, …): hunt groups,
pickup groups, account codes, header rules, SIPREC, push apps.

## 5. Sites

A site is its own stack with its own admin (`docs/HYBRID_CONTROL_PLANE.md`).
It manages its own settings with the same store and page. The settings the
cloud dictates go down the heartbeat, as sign-in security, the PIN policy
and the platform relay already do, and the site's admin refuses to change
them (`managed_by`). Platform settings do not sync wholesale (Q10).

The cloud's Sites page shows each site's configuration version and its
nodes' pending restarts, read-only, from the heartbeat.

## 6. Not in this project

- **Discovering inter-service URLs** from the service registry in place of
  settings.
- **One token for all service-to-service calls,** in place of a token per
  pair.
- **Tenant administrators editing settings.** Tenants keep the per-tenant
  settings they have; this is the platform's configuration.
- **Settings per region.** It could be a layer between platform and service
  if multi-region deployments need it.
- **Configuration of infrastructure FCP does not run:** Postgres, Redis,
  nginx, Prometheus.

## 7. Phases

Each phase is one PR off main, proved by tests and, from C3, by the nightly
stack. Phases C5–C8 move binaries in groups; until a binary has moved, it
keeps its file as today.

**C0 — Make the existing store safe.** A small PR, worth having whatever is
decided about the rest:
- per-node keys kept from each node's file in every binary that seeds, not
  just the conference server;
- secrets kept out of `config_settings` (`skip_serializing`, as `[push]`
  already is) and removed from rows and the audit log;
- change detection by a global version;
- `pbx.enabled` able to stick;
- the SBC loading the store before it builds anything;
- `updated_by` taken from the session;
- the conference watcher reloading through the store;
- a row that fails to deserialize refused with a warning.

**C1 — The catalog.**
- `fcp-settings` with every binary's config types and their `validate_config`.
- Descriptions, scope, apply and secret marks on every field; `schemars`.
- The CI test that no field is unmarked, and the generated `docs/SETTINGS.md`.
- Keys never read accepted with a warning.

C1 is five PRs, a group of binaries each, the library types they embed
marked with them. `PENDING` in `crates/fcp-settings/tests/catalog.rs` lists
the binaries still to move, and C1 ends with it empty:
- **C1a** (v0.25.746): the crate and its `#[section]` attribute
  (`fcp-settings-macros`, which refuses to compile a field without a
  description or a mark), the catalog read from each struct's JSON Schema,
  `docs/SETTINGS.md`, `fcp_settings::parse_file` warning of a key never read;
  the registrar, API gateway, jobs (with its CDR processor and archive
  sections), backup and link, and the admission section and S3 bucket
  they embed. A `content = "..."` mark takes records kept in a file (push
  apps) out of the settings (§2.9). Eleven keys were found never read.
- **C1b** (v0.25.747): fcp-sbc-core's sections and the SBC. The SBC's
  file moved to `fcp_settings::sbc`; the engine's sections stay in
  fcp-sbc-core, and the B2BUA's (fcp-b2bua-core) and the CDR node's
  (fcp-cdr) are marked where they live. 151 settings: 91 live, 12 restart,
  5 bootstrap, 6 content (trunks, LCR routes, header rules, the signaling
  ACL, SIPREC servers and rules) and 37 never read, among them most of
  `[core.security]`, the STUN and TURN servers, `enable_srtp`, XDP, and
  the B2BUA's `max_forwards`, anchoring flags and transfer checks. No
  shipped file set any of them. STIR/SHAKEN signing now needs only the key
  and the certificate's URL, since `signing_cert_path` was never read.
- **C1c** (v0.25.748): the call manager. Its file moved to
  `fcp_settings::call_manager`; the PBX (fcp-pbx), queue (fcp-queue),
  presence (fcp-presence), speech recognition (fcp-media) and SIP edge
  (fcp-sip) sections are marked where they live. 233 settings: 161 live,
  24 restart, 7 bootstrap, 13 content (trunks, hunt and pickup groups,
  client matter and authorization codes, file queues, platform webhooks,
  the edge ACL, the STT account, and the shared header rules and push
  apps) and 28 never read, among them the registrar's expiries,
  `call_timeout_seconds`, `enable_refer`, `media.codecs`,
  `queue.default_tenant_id`, presence federation and its per-AOR limits.
- **C1d** (v0.25.749): the conference, IVR, voicemail and media servers,
  the WebRTC gateway and the TTS server, each file moved to its module of
  `fcp_settings` (`conference`, `ivr`, `voicemail`, `media_server`,
  `webrtc_gateway`, `tts`); what needs the media stack stays in the
  binaries (the conference server's video and recording checks,
  forge-api's server config), and fcp-core's S3 bucket is marked. 494
  settings: conference 188 (132 live, 30 restart, 7 bootstrap, 1 content,
  18 never read), IVR 90, voicemail 93, media 36, gateway 65, TTS 22. Content:
  trunks, the IVR's and voicemail's routes, the TTS server's providers and
  the gateway's emergency numbers. Never read, besides the B2BUA keys of
  C1b: `media.codecs`, the conference's `enable_vad` and
  `default_max_participants`, the IVR's `tts_api_key` and `audio_path`,
  voicemail's `beep_audio_path`, the media server's `public_ip`, and the
  media server's and gateway's `shutdown_timeout_secs`, only ever logged.
- **C1e** (v0.25.750): the presence server, the admin and the events
  server, each file moved to its module of `fcp_settings` (`presence`,
  `admin`, `events`), and the admin's API sections marked where they live
  in fcp-core (rate limits, sessions, SSO, provisioning, redirection,
  firmware, captures, PSTN). 235 settings: presence 52 (31 live,
  10 restart, 9 bootstrap, 2 never read), admin 116 (98 live, 9 restart,
  6 bootstrap, 3 never read), events 67 (45 live, 12 restart, 7 bootstrap,
  3 never read). No content: the platform webhooks of §2.9 are the call
  manager's `[events] webhooks` (C1c). Never read: the admin's
  `service_type`, `min_connections` and `provisioning_auth_token`; the
  events server's `max_message_size`, `buffer_size` and
  `upstream.call_manager_url`; the presence server's
  `shutdown_timeout_secs` and `max_subscriptions`. The duplicates of
  §2.10 (session signing keys, the public URL, `allow_private_targets`,
  the realm) say in each copy's description where the other is and which
  is used. `PENDING` is gone: the catalog test now requires every binary
  with a file of its own to be in the catalog.

C1 is complete: sixteen services and 1,293 settings in the catalog, every
one described and marked.

Until a binary reads the store (C5–C8) it reads its file at startup, so a
change to any of its settings takes a restart; each setting's mark is what
it will do once it has moved, and `docs/SETTINGS.md` says so per service.

**C2 — The store and the API.** Two PRs:
- **C2a** (v0.25.751): `settings` and `settings_history` (migration 185;
  `fcp_core::settings`, the Postgres store, the sealed column in the
  re-encrypt pass), the layers and their rules, resolution and validation
  in `fcp_settings::store` (each value against its key's schema, then the
  resolved configuration through the service's struct and startup checks),
  §3's routes but import, export, restart and conflicts, history and revert,
  the admin's lifelines typed back, `system.settings_changed`. No binary
  reads the tables yet.
- **C2b** (v0.25.752): `fcp_settings::import` (a service's file and
  `config_settings` by §2.7's rule, conflicts, an export as one layered
  TOML document taken back as it was), migration 186 (`settings_imports`,
  `settings_conflicts`), `GET /export`, `POST /import`, `GET /conflicts`
  and settling one, `config_settings` imported once at the admin's start,
  `fcp-admin --export-settings`, `--import-settings`, `--reset-setting`,
  and `/api/v1/config` reading the settings over its rows and writing
  both stores. Still nothing a node runs with changes.

**C3 — Delivery.**
- The version on Redis and the beacon tick; the admin's internal fetch.
- The last-known-good file; `Settings<T>` handles.
- Applied version and pending restarts on the beacon.
- Bootstrap pins and drift; `--check-config` reporting them.
- Drain and restart.
- Proved with one binary, the registrar (small, with no store today).

C3 is two PRs:
- **C3a** (v0.25.753): the version on Redis, the admin's internal fetch and
  import behind `[settings] node_token`, `fcp_settings::client` (the
  import at first start, `Settings<T>` handles, live and restart keys, the
  last-known-good file, `FCP_SETTINGS=bootstrap-only`), pins and drift
  with `--check-config` reporting them, `settings` on the beacon, and the
  registrar on the store, proved by `fcp-registrar/tests/settings.rs`.
- **C3b** (v0.25.754): the admin showing what the beacons say (`GET
  /nodes/{id}`, the services list, `system.restart_pending` and
  `system.restart_completed`, `fcp_settings_restart_pending` and
  `fcp_settings_drift`) and drain and restart (`POST /nodes/{id}/restart`,
  the request taken by every service beacon, SIGTERM to itself, one node
  of a kind at a time), proved with the registrar. Telling a second admin
  before a lifeline change is left for C8 (§2.8).

**C4 — The page:** System › Configuration (§4), proved by Playwright. Done (v0.25.755; §4's as built): the schema's `lifeline` and
`not_stored` added for it; "use the file's value" left out, since a beacon carries
no drifting values.

**C5 — The call manager:** every non-bootstrap key from the store. Live
where marked:
- registrar and auth, timers, feature codes, limits, presence and queue
  globals, b2bua behaviour.

Its compose file shrinks to bootstrap.

**As built (C5, v0.25.756).** `fcp-call-manager` runs the C3a
`SettingsClient` (`reads_store` in the catalog): it imports its file at
its first start, starts on the last-known-good file while the admin is
away, reports pins, drift and pending restarts on its beacon, and takes
drain and restart as the registrar does (the beacon's request, SIGTERM to
itself, the drain wait read live). Its `FCP_CALL_MANAGER_*` variables and
flags are pins (`pins()` in `main.rs`; `[settings] admin_url` and `token`
have their own).
- **`config_settings` retired for it.** It neither seeds nor reads the
  rows: the nine `load_section` calls and the ten-second poll that applied
  `auth_enabled` and the voicemail and conference URIs are gone.
  `/api/v1/config` still writes both stores, so a change made there
  reaches the call manager through the settings. The admin's SIP realm
  (`fcp_api_core::sip_realm`) reads the platform's `registrar.realm` from
  the settings store before the call managers' old row.
- **Live where marked.** `live.rs` takes each change whole and tells what
  holds a part only when that part changed: the admission controller
  (`[admission]`, `calls.max_concurrent_calls`); the SIP handler's B2BUA
  policy, read per call (`set_b2bua_config`, the voicemail and conference
  URIs with it) and the conference placement's two limits; the registrar
  (`set_realm` making its authenticator again, `enable_auth`,
  `set_auth_invites`, `set_digest_uri_check`, `set_domain_aliases`,
  `set_provisioning_url`, `set_push`) and the presence handler's digest
  check beside it; the push sender made again for `[push] payload`; the
  PBX's feature codes and the node's parking range and timeout; the
  presence manager's limits and timers (`update_config`; on/off and
  federation stay as started) and the presence handler's expiry and
  SUBSCRIBE/PUBLISH rates; the edge guard, trusted edges and vouching
  (`[security]`, `[e911]`); the per-source limit's exemptions and the
  authentication block (`[sip] trusted_sources`, `auth_block_secs`,
  `max_auth_failures_per_source`); the header rules and the call signer,
  made again (`[header_manipulation]`, `[stir_shaken]`); the drain wait.
  What runs on a timer reads its handle each tick (the lease settle, the
  hoteling sweep, the presence cleanup, the queue sync and stats); the
  queue sync runs at once on a change and gives the queue manager its
  globals; the event forwarder and the queue's webhook are started again
  when their address or token changes (`live::respawn`); `http.api_token`
  and the realm on `/status` are read per request.
- **Re-marked restart, 37 keys**, each because what reads it is built
  once: `registrar.cache_ttl_secs` (the cache); `sip.local_ip`,
  `sip.local_uri` (the transports, UAC and local URI), `sip.tls_ca_path`
  (the TLS client), `sip.max_messages_per_source` (siphon-rs takes its
  limit once); `storage.max_replica_lag_secs` (the replica);
  `service.default_tenant_id` (handed to every component);
  `calls.enable_sdp` (the media profile); `trunk_routing.refresh_secs`
  (the refresh task); seven `cluster.*` (membership and the registries);
  `routing.hot_reload` and `rules_file` (the routing service); thirteen
  `media.*` (the media manager, its recorder, prompts and TTS);
  `queue.queue_audio_dir` (loaded at start). Three of the types are
  shared, and the mark goes with them: `cdr.dead_letter_days`,
  `fsync_interval_ms`, `segment_bytes` and `ship_batch` (the spool and
  shipper start with them, in the SBC too) and `stt.language` (the
  recognizer is made at start, in voicemail too). The call manager's
  catalog went from 161 live and 24 restart of 233 to 124 live and 61
  restart of 237 (four `[settings]` keys, bootstrap).
- **Shipped files.** `[settings] import_file` (a new bootstrap key of
  `NodeSettingsSection`, the registrar's too): a file of the service's
  settings imported with the node's own at its first start and never read
  again, so nothing in it is drift; the node's file wins where both set a
  key, and `--check-config` checks the two together. The compose and site
  call managers' files are their bootstrap, the one `${HOST_IP}` pin and
  `[settings]`; the rest is `configs/settings/fcp-call-manager.toml`,
  mounted at `/app/settings`. The admins have `FCP_ADMIN_SETTINGS_NODE_TOKEN`
  from `.env`'s `FCP_SETTINGS_NODE_TOKEN`, the call manager the same as
  `FCP_CALL_MANAGER_SETTINGS_TOKEN`, and it waits for the admin to be
  healthy. The single-node files do the same with
  `fcp-call-manager-local.settings.toml` and the admin's `node_token`.
- **The admin follows the realm** (v0.25.757). Without `[sip] realm`,
  the admin's realm is the platform's `registrar.realm` in the settings
  store, and `sip_realm::follow` looks at it every five seconds: a call
  manager's first-start import and a change at System › Configuration
  both reach it while it runs, the stored hashes made again in the new
  realm (except at a site) before new ones are made in it — the call
  managers take the realm live, so the admin cannot wait for its next
  start. `ApiState::realm()` reads the current one. A call manager on its
  file alone (no `[settings] admin_url`) writes nothing the admin reads,
  neither the store nor, since C5, `config_settings`: such a deployment
  sets `[sip] realm` on the admin (`docs/SINGLE-NODE-SETUP.md`). Proved by
  `fcp-admin/tests/sip_realm.rs` on the new model: the import followed,
  the realm changed through `/api/v1/system/settings` with no restart.
- **A node's own file is imported on the node's terms** (v0.25.757).
  A node's first-start import is checked by the service's node-file
  check (`Service::with_node_file_check`; the call manager's is
  `validate_node_file`): its startup checks without "`http.api_token` on a
  public bind", because that token is usually a pin the store never sees
  and the node holds itself to the rule with its pins at every start and
  in `--check-config`. Held to the whole rule, the compose seed's import
  (a public `[http] bind_address`) was refused as a whole group in
  v0.25.756. A change made at the admin is still held to the whole rule.
- **Proved** by `fcp-call-manager/tests/settings.rs` against a real admin,
  Postgres and Redis: the first start's import, a feature code moved, the
  B2BUA's Min-SE raised (a short session refused 422), the SUBSCRIBE rate
  lowered (503), the operator token and the realm a challenge names, all
  without a restart; a listener pending on the beacon; a start on the
  last-known-good file with the admin down; a pin winning. The compose
  stack test runs the shipped files, so the call manager it finds on the
  cluster page was clustered by its imported seed; `import.rs`'s
  `the_shipped_call_manager_seeds_import_whole` checks the three seeds.

**C6 — The SBC, registrar and presence server:** live admission, rate
limits, the security and NAT rules, header manipulation, STIR/SHAKEN and LCR
behaviour (rebuilt on change).

**As built (C6, v0.25.759).** `fcp-sbc` and `fcp-presence` run the C3a
`SettingsClient` as the call manager does (`reads_store` in the catalog):
the first-start import with `[settings] import_file`, the last-known-good
file while the admin is away, pins, drift and pending restarts on the
beacon, drain and restart. Both gained `--settings-admin-url` and
`--settings-token` (`FCP_SBC_SETTINGS_*`, `FCP_PRESENCE_SETTINGS_*`). The
start that both share went into `fcp_settings::client::prepare` (the file,
the node file with its import, the node id written when the file names
none, the flags over `[settings]`) and `client::check_config`
(`--check-config` on the composed settings, with the file report);
`fcp_settings::read_file` reads the file or its default.
- **`config_settings` retired for them.** Neither reads the rows: the
  SBC's `load_section("sbc")` and the presence server's, and both
  ten-second polls, are gone.
- **The SBC's pins** are `core.tls_bind`, `tls_cert`, `tls_key`,
  `ws_bind`, `wss_bind` and `core.storage.database_url` from their flags
  (before C6 the flags were read beside the file, not as pins), with the
  settings flags. `--bind`, `--health-bind`, `--health-api-token` and the
  log flags were never settings and stay flags. An empty variable pins
  nothing. The SBC's own checks only warn (`SbcConfig::validate`), so its
  settings client refuses nothing at startup; a part `live.rs` cannot make
  from new values is not applied, said, and the one before stays.
- **The SBC live** (`crates/fcp-sbc/src/live.rs`), each part told when it
  changed: admission (`update_config`); the B2BUA's policy on the SIP
  handler (`set_b2bua_config`); `[core.e911]` trusted edges and vouching;
  `[core.security]` into the enforcement handler, read per message
  (`set_security`: the size limit, the malformed policy, the ACL's
  action), the per-source limit's exemptions installed again (trusted
  sources and edges with the trunks, bound sites and cluster members) and
  the authentication block (`auth_block::control().configure`);
  `[core.rate_limit]` made again (`set_rate_limiter`; its counts start
  over); the header rules' engine made again into a slot shared by ingress
  and egress (the HMR dispatcher always wraps the transport now and passes
  through while it is off); STIR/SHAKEN's verifier and signer made again
  into slots (the signing dispatcher always wraps, `StirMetrics` always
  exists, and `/admin/stir-shaken` says `enabled` from the verifier, so
  turned off it says false with what it counted); LCR's policy on the trunk
  router (`TrunkRouter::set_lcr`, one `RwLock<Arc<Lcr>>`; the router is
  always made with the trunk set, so LCR can be turned on); the metrics
  snapshot's interval read each tick; the drain wait. The routes, rules,
  trunks, ACL entries and SIPREC servers stay in the node's file (content,
  §2.9).
- **The presence server live** (`apply_live` in its `main.rs`): admission;
  the presence manager's limits (`update_config`) and the handler's
  default expiry; digest authentication on or off, its realm and URI check
  (`set_digest_auth`); the exemptions and the authentication block; the
  cleanup interval read each sweep; `http.api_token` read per request
  (`AppState.api_token` a settings handle); the drain wait. Its
  `[presence]` table left out no longer gives zero limits: it defaults as
  each key says.
- **Re-marked restart.** The SBC, 16 keys: `core.nat.external_ip`,
  `enable_transcoding`, `enable_dtmf` (the media relay is built at startup
  and its address handed to the call handler); `core.siprec.policy`,
  `local_capture_enabled`, `recording_dir`, `recording_format` (the
  recorder and local capture are made at startup and handed to the call
  hooks); `core.lcr.quality_window_secs` and
  `core.metrics.per_trunk_metrics` (the trunk quality tracker);
  `core.security.max_messages_per_source` (siphon-rs sets its limiter
  once); `core.storage.max_replica_lag_secs` (the replica);
  `core.external_domain` and `core.default_tenant_id` (the registrar, the
  call handler and the sites' link accounts are made with them);
  `cluster.region`, `heartbeat_interval_secs`, `heartbeat_ttl_secs`
  (membership is joined with them). The presence server, 13:
  `service.default_tenant_id`, `sip.local_ip`, `sip.local_uri`,
  `sip.max_messages_per_source`, `storage.max_replica_lag_secs`,
  `xcap.enabled` and `root_path` (the routes), the three `webhooks.*`
  retry keys (the dispatcher), and the three `cluster.*`. The SBC went
  from 87 live and 16 restart to 71 and 32; the presence server from 31
  and 10 to 18 and 23. LCR's `min_asr` turned on while the node runs
  without a quality tracker (none was made at its start) filters nothing
  until the next start, and says so.
- **The registrar** was live where C3a made it (admission, trusted
  sources, the authentication block, realm, auth, push and the drain
  wait); `sip.max_messages_per_source` stays restart. Its startup checks
  are split like the call manager's (`registrar::validate_node_file`, the
  node-file check), and its compose file is now its bootstrap and
  `[settings]`, the rest `configs/settings/fcp-registrar.toml`.
- **Shipped files.** The compose SBC, presence server and registrar files
  are their bootstrap and `[settings]` (the SBC's trunk to the call manager
  stays, as content); the rest is `configs/settings/fcp-sbc.toml`,
  `fcp-presence-server.toml` and `fcp-registrar.toml`, mounted at
  `/app/settings`. Each has its settings token from `.env`'s
  `FCP_SETTINGS_NODE_TOKEN`, its last-known-good file in a volume of its
  own (`sbc-data`, `presence-data`, `registrar-data`, at `/app/data`;
  re-derivable, so not in the backup), and waits for a healthy admin. The
  site compose project runs none of the three. The single-node files are
  `fcp-sbc-local.toml` with `fcp-sbc-local.settings.toml` and
  `fcp-presence-local.toml` with `fcp-presence-local.settings.toml`. The
  presence server's and registrar's node-file checks leave a public HTTP
  bind's token to the node's pins, as the call manager's does.
- **Proved** by `fcp-sbc/tests/settings.rs` (the import, its trunk left in
  the file; `max_cps`, STIR/SHAKEN on and the message size limit (a 513)
  changed live; `core.ws_bind` pending; a start on last-known-good with the
  admin down, the listener taken then; `FCP_SBC_WS_BIND` winning) and
  `fcp-presence-server/tests/settings.rs` (the import; the API token and
  the realm a SUBSCRIBE's challenge names changed live; `sip.tcp_bind`
  pending; last-known-good; `FCP_PRESENCE_API_TOKEN` winning), against a
  real admin, Postgres and Redis. `import.rs`'s
  `the_shipped_c6_seeds_import_whole` checks the five new seeds.

**C7 — The conference, IVR, voicemail and media servers, and the WebRTC
gateway.**

**As built (C7, v0.25.761).** `fcp-conference`, `fcp-ivr`,
`fcp-voicemail`, `fcp-media` and `fcp-webrtc-gateway` run the C3a
`SettingsClient` as the call manager, SBC and presence server do
(`reads_store` in the catalog): `fcp_settings::client::prepare` and
`check_config`, the first-start import with `[settings] import_file`, the
last-known-good file while the admin is away, pins, drift and pending
restarts on the beacon (`.settings(settings.beacon())`), drain and
restart. Each gained a `[settings]` section, `--settings-admin-url` and
`--settings-token` (`FCP_CONFERENCE_SETTINGS_*`, `FCP_IVR_SETTINGS_*`,
`FCP_VOICEMAIL_SETTINGS_*`, `FCP_MEDIA_SETTINGS_*`,
`FCP_WEBRTC_GW_SETTINGS_*`), and a node-file check that leaves its HTTP
token to the node's pins (`validate_node_file` in each catalog module): the
conference server's two `http.auth_token` rules (it keeps "a public bind
needs `auth_enabled`"), the IVR's and voicemail server's `http.api_token`
on a public bind, the media server's and gateway's `auth.tokens`. `--check-config`
holds a file that names an `import_file` to that node-file check alone and
the file with its import to the whole rule: a media server's bootstrap has
no token of its own, and was refused before (`client::check_config`, which
every node on the store shares).
- **`config_settings` retired for them.** No `load_section`, no ten-second
  poll; the conference server's file watcher (`run_config_watcher`, which
  re-read the file and the stored `[conference]` and `[ai]`) is gone, so
  `service.config_reload_interval_secs` is marked unused. The media
  server's removal of an `auth` row an earlier release stored went with it
  (its `tests/config_store.rs` replaced by `tests/settings.rs`), as did
  `voicemail-server/tests/messages.rs`'s test of the stored
  `[voicemail]` row.
- **Pins.** Each binary's `FCP_*` variables and flags: logging, the SIP
  binds, `sip.local_ip` and `media.public_ip` from `--public-ip`,
  `storage.database_url`, the HTTP token (`http.api_token`,
  `http.auth_token` or `auth.tokens`, split on commas), `events.auth_token`,
  the IVR's `flows.tts_remote_token`, the conference server's
  `conference.join_secret` and `cluster.secret`, `http.bind_address`, and
  the settings flags. An empty variable pins nothing.
- **Live.** A shared `fcp_settings::client::respawn` (moved from the call
  manager's `live.rs`, which re-exports it) restarts a task when its part
  of the settings changes: the event forwarders (the voicemail server's
  forwarder and its mailbox-event subscriber as a pair). Then each
  binary's `apply_live`:
  - the IVR: admission (`update_config`), the B2BUA's policy
    (`set_b2bua_config`, shared with the call manager, where it is live),
    `flows.default_flow_id` (the `_default` route replaced), the exempt
    sources, the drain wait; `http.api_token` read per request;
  - the voicemail server: the same, with `voicemail.default_mailbox_id`
    and `access_extension` (the old route removed, the new one added);
  - the conference server: admission, the B2BUA's policy, `[conference]`
    and `[ai]` into the handler (`reload_config`, with the join and exit
    tones it generated at startup filled in again where the new section
    names none), the stream bucket made again from `[conference.hls]`
    (`set_hls_bucket` takes `&self`; a stream being written keeps the
    bucket it started with, and the recording sweep asks for the bucket
    each pass), `sip.trusted_edges` into both handlers, the exempt sources,
    the drain wait; `http.auth_enabled` and `auth_token` read per request
    (`ConferenceState.auth`), `service.shutdown_timeout_secs` read at
    shutdown;
  - the gateway: admission, the exempt sources, the drain wait; the
    operator tokens (the gateway's middleware and forge-api's, the latter
    given an `AuthConfig` per request), `http.trusted_proxies`,
    `public_join` and `serve_join_page` read per request (`ApiState`
    settings handles);
  - the media server: nothing. forge-api's `ApiServer` is built once from
    its config, with no setters, so every key it takes is restart.
- **Re-marked restart.** The conference server, 31 (128 live and 34
  restart before, 96 and 65 after): `service.default_tenant_id`;
  `sip.local_ip`, `local_uri`, `max_messages_per_source`;
  `storage.max_replica_lag_secs`; `media.public_ip`;
  `http.rate_limit_rps`, `max_body_size_kb` (the router's layers) and
  `advertised_address` (membership); the seven `tts.*` (the speech
  service, and the tones written to its cache); `conference.recordings_dir`,
  `announcements_dir`, `recording_cleanup_interval_secs`,
  `recording_retention_days`, `recording_size_check_interval_secs` (the
  startup tasks and the beacon's disks); `cluster.secret`,
  `migration_timeout_secs`, `speaker_interval_ms`, the three `trunk_*`,
  `region` and both heartbeats. The IVR, 13 (51/12 to 38/25):
  `service.default_tenant_id`, the three `sip.*`, the replica lag,
  `media.public_ip`, `flows.tts_language`, `tts_voice`, `tts_remote_url`,
  `tts_remote_token` (the media manager's speech service is made at
  startup) and the three `cluster.*`. The voicemail server, 15 (54/12 to
  39/27): the same base, with `voicemail.recordings_dir`,
  `greetings_dir`, `max_message_duration`, `max_messages_per_mailbox`,
  `play_beep` and `default_greeting_path` (the flow engine's voicemail
  nodes are made with them). The media server, every live key, 15 (15/12
  to 0/27). The gateway, 28 (42/14 to 14/42): the HTTP layers (CORS,
  origins, rate limits, `public_url`), `media.public_ip`, the SIP
  addresses and `outbound_proxy`, `[webrtc]` and its STUN, TURN and browser
  ICE servers, `[conference]` (the session manager and placement are made
  once) and `cluster.*`. `tls.enabled` on the media server and gateway
  moved from service to node scope: it goes with the node's certificate,
  and held at the kind's layer the shipped seed's import was refused
  (enabled without a certificate the store could see).
- **Shipped files.** The compose files for the five are their bootstrap and
  `[settings]`; the rest is `configs/settings/fcp-conference-server.toml`
  (and `.gpu.toml` for the GPU overlay, with `video_device`; on a stack
  that already ran without the GPU the key is set for the node at the
  admin, the import being once), `fcp-ivr.toml`,
  `fcp-voicemail-server.toml`, `fcp-media-server.toml` and
  `fcp-webrtc-gw.toml`. Each has its settings token from
  `FCP_SETTINGS_NODE_TOKEN`, waits for a healthy admin, and keeps its
  last-known-good file at `/app/data` in a volume of its own
  (`conference-data`, `ivr-data`, `voicemail-settings` — `voicemail-data`
  is its mailboxes — `media-data`, `webrtc-gw-data`; re-derivable, so not
  in the backup). The single-node files are reduced the same way, with
  `fcp-{conference,ivr,voicemail,media,webrtc-gw}-local.settings.toml`.
  Content stays out of the store: the IVR's and voicemail server's trunks
  and the gateway's `[e911]` are as C1 marked them. The site compose
  project runs none of the five.
- **Proved** by a `tests/settings.rs` in each of the five crates, against a
  real admin, Postgres and Redis: the first start's import; the IVR's API
  token and default flow, the voicemail server's API token and access
  extension, the conference server's HTTP token, the gateway's operator
  tokens and join page changed live; `sip.tcp_bind` (the gateway's
  `sip.udp_bind`; the media server's `auth.tokens`) pending on the beacon;
  a start on last-known-good with the admin down, the restart key taken
  then; the token's `FCP_*` pin winning. `import.rs`'s
  `the_shipped_c7_seeds_import_whole` checks the eleven new seeds.

**C8 — The admin, API gateway, events, jobs, backup, TTS and link.** The
duplicates collapse (§2.10).

**As built (C8a, v0.25.762): the six beside the admin.** `fcp-api-gateway`,
`fcp-events-server`, `fcp-jobs`, `fcp-backup`, `fcp-tts` and `fcp-link` run
the C3a `SettingsClient` as C5–C7's binaries do (`reads_store` in the
catalog): `prepare` and `check_config`, the first-start import with
`[settings] import_file`, the last-known-good file, pins, drift and pending
restarts on the beacon, drain and restart. Each gained a `[settings]`
section and `--settings-admin-url`/`--settings-token`
(`FCP_GATEWAY_SETTINGS_*`, `FCP_EVENTS_SETTINGS_*`, `FCP_JOBS_SETTINGS_*`,
`FCP_BACKUP_SETTINGS_*`, `FCP_TTS_SETTINGS_*`, `FCP_LINK_SETTINGS_*`). The
TTS server's and events server's node-file checks leave their tokens to
pins (the events server's "a public bind needs `auth.token`" moved from
`main.rs` into `fcp_settings::events::validate_config`); the link's leaves
out its two cloud addresses, which are bootstrap. The admin followed in
C8b.
- **The link.** It takes its settings from its site's admin, the same
  store the site's call manager has used since C5. That is C8's, not
  C10's: C10's "sites on the store" is the cloud's view of a site through
  the heartbeat, which this does not touch, and nothing here crosses the
  link. Its bootstrap is the node id, the cloud's addresses, the
  enrollment token, `state_dir`, `cloud_ca`, the site's database and
  Redis, and logging.
- **`config_settings` retired for them.** The events server's
  `load_section` of its operational sections and its ten-second poll are
  gone, with `tests/config_store.rs` (#341's test of the stored
  `[event_bus]` row).
- **Pins.** Each binary's `FCP_*` variables and flags: logging, the
  listeners, Redis and database URLs, the tokens (the gateway has none;
  `events.auth_token`, `auth.session_signing_key`; the backup's
  `http.token` and `events.auth_token`; the TTS server's `auth.tokens`,
  split on commas; the link's `site.push_token` and its cloud addresses
  and enrollment token), `workers.count`, and the settings flags. The
  events server's `FCP_EVENTS_NOTIFY_CALL_TOKEN` is not a pin: it is laid
  on an existing `[notifications.call]` after composition, so that it
  does not make a table without its `call_manager_url`.
- **Live.** The gateway: each backend's address and probe (the health
  loop re-reads its backend each round and wakes on a change), the
  request timeout, the rate limit (its buckets cleared when the section
  changes) and the cache, read per request. Jobs: each worker reads its
  section and the retry policy per job; a changed `[cdr]` or
  `[cdr_archive]` restarts that role in place; the shutdown wait is read
  at shutdown. Backup: all but three keys (its listener, restic's layout
  and what restores may do), read each round (the poll interval, the
  events client) and per request (the API token).
  The TTS server: its tokens, per request. The events server: its token
  and session signing keys (the authenticator rebuilt) and the
  connection limits (`ConnectionManager::set_limits`). The link: the push
  token, read per push.
- **Re-marked restart.** The gateway, 4 (23 live and 1 restart before, 19
  and 5 after): the three CORS keys and `compression_enabled` (layers
  built into the router). The TTS server, 10 (12/2 to 2/12): the default
  provider, cache, language and voice, the recognizer's default and
  language (the providers are made at startup), and `[cluster]`. The
  events server, 38 (45/12 to 7/50): the notifier and its channels, the
  voicemail mailer, the webhook dispatcher, `[cluster]`, the WebSocket
  heartbeat and timeout, and the stream consumer's claim wait — each
  made once at startup. The link, 15 (16/3 to 1/18): the heartbeat's
  first interval, the request timeout, the sync's feed wait, the
  shipper's batch and interval, `file_roots`, the forwarders' switches,
  `firmware_dir`, the cluster reader's TTL and the mailer's keys — each
  given to a task started once. Jobs and backup unchanged.
- **Defaults that depend on a table** (§2.10): a key alone in its table
  is now read as the code's default for the others, checked for every
  service by `catalog.rs`'s `a_key_alone_in_its_table_is_read` — the
  import writes only what differs from the default, so a table it writes
  is often partial. Two failed it: the gateway's `[backends.admin]`
  without `url` (now a per-field default) and the SBC's four
  `[core.rate_limit.per_ip.*]` entries, each with its own defaults (now
  each key read over its method's default).
- **Shipped files.** The compose files for the five cloud services are
  their bootstrap and `[settings]`, with `configs/settings/fcp-api-gateway.toml`,
  `fcp-events-server.toml`, `fcp-jobs.toml`, `fcp-backup.toml` and
  `fcp-tts-server.toml`; the TTS server's speech providers were in its
  file (content, C9) until v0.25.889 put them in its seed, so its own file
  sets nothing the store holds once they move, and the events server's voicemail `public_url`,
  which names `${HOST_IP}`, stays its own (until C8b, which made it the
  admin's public URL). Each takes its token from
  `FCP_SETTINGS_NODE_TOKEN`, waits for a healthy admin (the admin no
  longer waits for the events server), and keeps its last-known-good file
  in `gateway-data`, `events-data`, `jobs-data`, `tts-data` (at
  `/app/data`) or fcp-backup's own `backup-data`, none of them in the
  backup. The site project's link and fcp-backup do the same against the
  site's admin (`site/configs/settings/fcp-link.toml`, `fcp-backup.toml`;
  the link's cache in `link-settings`, apart from `link-data`). The
  single-node files are reduced with
  `fcp-{api-gateway,events-server,jobs,tts}-local.settings.toml`.
- **Proved** by a `tests/settings.rs` in each of the six crates, against a
  real admin, Postgres and Redis: the import; a live change (the gateway's
  backend address and rate limit, jobs' retry policy and job timeout, the
  backup's API token, the TTS server's tokens, the events server's token
  and connection limit, the link's push token); the listener pending on
  the beacon; a start on last-known-good with the admin down, the listener
  taken then; a pin winning. `import.rs`'s `the_shipped_c8_seeds_import_whole`
  checks the eleven new seeds.

**As built (C8b, v0.25.763): the admin on its own store.** With `[settings]
node_token` set the admin reads the settings store it keeps, through the same
`SettingsClient` as every node, its `Source` the store itself
(`fcp_api_core::v1::settings_delivery::StoreSource`) rather than HTTP. Its
first start imports its own file and `[settings] import_file` once (§2.7);
an admin's import writes the lifelines it is running with, and an events
server's the signing keys it shares with the admin. It keeps a
last-known-good file at `[settings] cache_file` and names its settings on its
beacon. Without a `node_token` it runs on its file alone, as before;
`FCP_SETTINGS=bootstrap-only` starts it on its file and defaults.
- **Live.** The router is rebuilt on every change and served through a
  swappable handle, so a live key takes the next request: `security.*`,
  public sign-up, `deployment_mode` and `provisioning_require_https`,
  `[conference]` (the gateway URL and tokens), `[backup]`, and from
  `fcp-core` the session lifetimes, `[api.sso]`, `[api.provisioning]`,
  `[api.redirection]`, `[api.rate_limit]` and the firmware and capture stores.
- **Re-marked restart** (98 live and 9 restart before, 45 and 62 after):
  everything made once at startup — `sip.realm` and the five directories,
  `[webhooks]`, the link's certificate lifetime, heartbeat and SIP host and
  realm, `[e911.validator]`, `[compliance]`, `[retention]`, `[tts]`,
  `service.default_tenant_id`, `api.managed_by`,
  `storage.max_replica_lag_secs`, `[events]`, `services.forget_after_days`,
  `[call_manager]`, `[pstn]` (its providers, ranges and sweeps), and the
  lifelines (`api.auth_enabled`, `api.auth_token`, `api.session.signing_key`,
  `api.session.previous_signing_keys`; `api.bind_address` already was).
- **Lifelines (§2.8).** A saved lifeline is held at its started value on
  every admin and is pending on their beacons. The admin the operator is
  using refuses its own restart (409) while another admin that is up still
  has restarts pending: restart that one first, sign in there, then restart
  this one from it.
- **Recovery (§2.8).** A stored configuration the admin's own checks refuse
  at start is replaced by the last-known-good file when it holds another
  version. Otherwise the admin stops with
  `fcp_settings::client::RECOVERY`, which names the page,
  `fcp-admin --reset-setting <key> [--service <kind>] [--node <id>]` while
  it is down, and `FCP_SETTINGS=bootstrap-only`. A setting that passes the
  checks and still stops the start (a listener on an address the host
  does not have) is recovered the same two ways. An admin that cannot bind
  its listener now stops and names them; before, it ran on with nothing
  listening.
- **The duplicates (§2.10).** A shared key is one platform row, read by each
  service under its own name (`fcp_settings::store::SHARED_KEYS`):
  `api.session.signing_key` and `api.session.previous_signing_keys`,
  sealed, are the events server's `auth.session_signing_key` and
  `auth.previous_session_signing_keys`. `api.sso.public_url` is the admin's
  `api.provisioning.public_url` and the events server's and link's
  `voicemail_email.public_url`. A write to another name at the platform is
  refused with the name to set. The inter-service URLs (the admin's
  `call_manager.url`, `conference.server_url`, `backup.url` and
  `tts.remote_url`, and the events server's
  `notifications.call.call_manager_url`) were platform settings since C1.
  They stay apart: sharing the call manager's would make the events server
  a `[notifications.call]` table and turn its call channel on.
- **Upgrade.** At each start the admin folds platform rows under another
  name into the shared one (`settings_import::fold_shared_keys`, an import
  with source `shared_keys`). A value moves when the shared name is unset.
  A disagreement keeps the shared name's value and is listed at
  `GET /conflicts` as "the platform's `<name>`, before it was `<shared>`".
- **Shipped files.** The compose admin's file is its bootstrap: node id,
  storage, cluster, logging and `[settings]`. Its settings are in
  `configs/settings/fcp-admin.toml`, whose `${HOST_IP}` is resolved at the
  import, so the public URL reaches the store. Its last-known-good file is
  in `admin-settings` at `/app/lkg`, left out of backups because it holds
  secrets opened. The events server's `[voicemail_email] public_url` pin is
  gone: it reads the admin's public URL. The site project's admin does the
  same (`site/configs/settings/fcp-admin.toml`). The single-node
  `fcp-admin-local.toml` is reduced, its settings in
  `fcp-admin-local.settings.toml`. The UI writes a shared key under its
  stored name (`stored_as` on the schema's key).
- **Proved** by `fcp-admin/tests/settings.rs`, against a real Postgres and
  Redis:
  - the import, and public sign-up turned on live;
  - the token changed on two admins, pending on both, the one in use
    refused its restart until the other is back on the new token;
  - a listener moved to an address the host does not have, the start
    refused naming the way out, the row removed by `--reset-setting`, and
    the listener put back from an admin started `bootstrap-only`;
  - one signing key accepted by the admin and the events server.

  `api_postgres`'s `shared_keys_written_under_each_name_are_folded_into_one`
  proves the fold and its conflict, and `import.rs`'s
  `the_shipped_c8b_admin_seeds_import_whole` proves the three admin seeds.
- **Fixed after (v0.25.764).** A last-known-good file that says a node's
  file was imported is no longer believed where the store says it was not
  (a file from another database: a restore, or test admins sharing a path):
  the node imports before it runs. The admin had skipped its import at
  start and made it on its next poll, after other nodes had fetched, which
  left them behind until the version was told again (#557's CI failure).

**C9 — Content out of files** (§2.9): imports, tables and pages, one group per
PR. Trunks first; then queues; then hunt groups, pickup groups and account
codes; then header rules, ACLs and SIPREC; then push apps and speech
providers; then webhooks and DID routes.

**As built (C9a, v0.25.765): trunks.** The `[[trunks]]` of the call manager,
conference server, IVR and voicemail server and the SBC's `[[core.trunks]]`
are platform trunks in the `trunks` table (`tenant_id` NULL), which P2a's
`TrunkSet` already loaded beside the file's.
- **Whose.** A platform trunk is shared, but a node's file trunk was that
  node's: the SBC's `call-manager` trunk is the PBX behind it, not a carrier
  for the call manager. So a trunk names the kinds of node that route by it,
  `trunks.used_by` (migration 187: `call-manager`, `sbc`, `conference`,
  `ivr`, `voicemail`; empty is every one, as P2a's provider trunks are).
  `TrunkSet::for_node_kind` keeps the stored platform trunks of the node's
  kind. A tenant's trunk names none (400).
- **The move** (`fcp_settings::content`, `fcp_api_core::v1::content_import`).
  The node's first-start import (`POST /internal/v1/settings/import`)
  carries its records beside its file: the file's, else its import file's,
  as the node reads them, `${NAME}` and secret references resolved, since
  the admin cannot read the node's environment. The admin moves them before
  it imports the settings, all or none: a trunk naming a tenant, a site or
  a link, or failing `Trunk::validate`, refuses the whole import (400,
  nothing written), and the node runs on its file, asking again at each
  poll, until the file is fixed. Each trunk keeps its file key
  (`platform:<name>`), so health, leases, registrations and records go on
  naming it, and is used by the node's kind. A platform trunk of that name
  already there (case aside) is the same carrier: it stands, the kind is
  added to its users, and the fields this node's copy differs in are named
  in the move's report for an administrator to settle. The move is
  recorded once per node and group, as an import with source `content`
  and `once = node-content:<kind>:<node>:<key>`; a node that keeps no
  records records nothing, so trunks first written into its file later move
  at its next start. An upgraded node, its settings imported before C9a,
  moves at its next start: the delivery names the groups moved for it
  (`Delivery.moved`), and a node whose file sets one not named imports
  again (`NodeFile::pending_moves`).
- **What is left in the file** is drift from then, as a store key is
  (§2.7): reported on the beacon and in the log ("records moved to their
  tables"), never applied. A node on its file alone (no `[settings]`) or
  started `FCP_SETTINGS=bootstrap-only` still routes by its file's trunks,
  and so does a node whose move has not been recorded; where a file trunk
  and a stored one share a key, the file's wins until the move is recorded
  and the node restarts. `POST /system/settings/import` and
  `--import-settings` do not move records: they report them, as before.
- **Live.** Every component builds from the set as it is, not from the
  file:
  - credentials: `TrunkCredentialProvider::following` reads the set's
    platform trunks at each challenge (and P2b's per-INVITE accounts
    already did);
  - health checks and trunk registrations already followed `set.all()`;
  - the SBC's peer map (which trunk a source is), each trunk's STIR/SHAKEN
    modes and its header rules' engine are made again whenever the stored
    platform trunks change (`TrunkSet::subscribe`,
    `fcp_sbc::live::spawn_trunk_watch`, names resolved off the runtime), and
    the quality tracker tracks a new trunk; the egress dispatchers and the
    enforcement handler share them through a `Slot`. The SBC's `/admin/trunks`
    lists the set's.
  - the call manager applies a trunk's header rules by its name, so it
    needs nothing more.
  A change reaches a node as tenants' trunks always did: on
  `system.config_changed` (entity `trunk`) where the node hears it, else at
  the backstop (the call manager's `[trunk_routing] refresh_secs`, the
  SBC's 15 s, 60 s elsewhere). What a trunk is made of at the start (the
  transport it listens on, `[core.header_manipulation]`'s rule set) is
  unchanged.
- **API and page.** `GET/POST /api/v1/system/trunks`,
  `GET/PATCH/DELETE /api/v1/system/trunks/{id}` for platform administrators
  (`system_config`): ids `platform:<name>`, names unique among platform
  trunks (409), no site, `used_by` checked, sorted and deduplicated, a
  provider connection's trunk changed only through its account. System ›
  Platform Trunks is the Trunks page over them, with "Used by". A site's
  admin edits its own platform trunks: they are not journaled (no tenant).
- **Shipped files.** The compose SBC's one trunk, the call manager behind
  it, is in its seed (`configs/settings/fcp-sbc.toml`) and moves at the
  first start; its file is bootstrap alone. No other shipped, site or
  single-node file had trunks.
- **Proved** by `fcp-call-manager/tests/settings.rs`
  (`the_call_managers_trunks_move_to_the_table_and_follow_it`: moved with
  its key and kind, drift on the beacon, a call out on it, the port edited
  in the admin carrying the next call, nothing moved again at a restart),
  `fcp-sbc/tests/settings.rs` (moved, drift, a trunk saved for the SBC
  routed by within seconds and one for the call manager not),
  `api_postgres`'s `a_nodes_trunks_move_to_the_table_once_and_are_edited_there`
  (once per node, a second kind's copy of a name, a refused move, the
  routes), and the units in `fcp-settings` (compose, pending moves),
  `fcp-sbc-core` (the set by kind, credentials following the set).

**As built (C9b, v0.25.766): queues.** A call manager's `[queue.queues.*]`
are rows of `queue_configs`, moved by C9a's mechanism
(`fcp_settings::content`'s `Table::Queues`).
- **The fields.** What the file sets beyond the table's columns is one
  JSONB column, `queue_configs.options` (migration 188,
  `fcp_core::QueueOptions`): the display name, the overflow list,
  `announce_eta`, agents' skills, priorities and weights, the DTMF exits,
  the callback key, attempts and delay, priority escalation, the inline
  hours (`hours`: days 0–6, `opens` and `closes` as `HH:MM`; not `start_time`, since an API key ending `_time` is an RFC 3339 instant) with `closed_destination`,
  the entry and connect prompts, the recording format, the SLA warning,
  the announcement language and the campaign's switch, ratio and wait.
  Every field has the file's default, so `{}` (every queue made before) is
  a queue as it always ran; one fix falls out: a stored queue's campaign
  waited 15 s for an agent where the file's default is 30. The record and
  the runtime queue convert both ways in `fcp_queue::record`
  (`QueueConfig::to_record`/`from_record`), so a queue moved and read back
  runs as the file's did. `QueueOptions::problems` checks the days, times,
  keys (one of 0–9, `*`, `#`; the callback key not also an exit), format,
  percentages and ratio. Sites get it with the row, as they get every
  column (the record's JSON).
- **Whose.** A file queue ran in the node's default tenant
  (`service.default_tenant_id`, the nil tenant when unset), so that is
  where it moves. The admin cannot read the node's value, so a moved key
  may name context keys (`Moved.context`) the node sends with its records
  (`NodeFile::moved_content`); the admin takes that, else the store's value
  for the node, else the nil tenant.
- **Names.** The row's `name` is the file key, which `queue:<name>`
  targets, agents' `*50` log-ins and statistics name the queue by; the
  file's `name`, when it differs, is `options.display_name`. Names and
  extensions stay unique per tenant (TENANT_SCOPE 4b).
- **Clashes,** all or none as C9a's: a queue of that name already in the
  tenant (case aside) is the same queue, moved by another call manager of
  the deployment: it stands, and the fields this node's copy differs in are
  named in the move's report. A new queue whose number is taken in the
  tenant (another queue, an extension, a parking lot or a meeting room,
  `numbers::ensure_free`), two of the file's on one number, a queue without
  a name or number, or options that fail their check refuse the whole
  move (400/409, nothing written); the node runs on its file and asks again
  at each poll until it is fixed. The move is recorded once per node and
  group, apart from the trunks'.
- **What is left in the file** is drift from then. The call manager's
  `with_file_queues` reads its file's queues again (at each sync, SIGHUP
  and `/queues/reload`) only on its file alone (`FileOnly`,
  `BootstrapOnly`); under delivered settings it runs what the composed
  settings hold — the file's until the move is recorded, none after.
- **Live.** The queue sync already reads every tenant's rows every
  `[queue] store_sync_secs` and on a settings change, so an edit (a rename
  included) is run within that.
- **API and page.** `QueueConfigResponse.options`; create and update take
  `options`, replaced whole (a field left out is its default) and checked
  (400). The Queues page has a "More" section with every option (hours as
  `days HH:MM-HH:MM` lines, maps as `key=value` lines).
- **Shipped files.** No shipped, site or single-node file had queues.
- **Proved** by `fcp-call-manager/tests/settings.rs`
  (`the_call_managers_queues_move_to_the_table_and_follow_it`: moved into
  the default tenant with every field, drift on the beacon, renamed in the
  admin and run by its new name with the file's not run beside it, nothing
  moved again at a restart), `api_postgres`'s
  `a_nodes_queues_move_to_the_table_once_in_its_tenant` (the tenant from
  the node, a taken number and a doubled one refused with nothing written,
  once per node, a second node's copy standing with its difference named)
  and `a_queues_options_are_kept_and_checked`, and the units in
  `fcp-queue` (the round trip) and `fcp-api-core` (differences).

**As built (C9c1, v0.25.767): hunt and pickup groups.** C9c is split:
C9c1 moves hunt and pickup groups; C9c2 the client matter and forced
authorization codes, which nothing in the call path reads today
(`PbxHandler::check_authorization_required` has no caller), so moving
them means deciding first where they are enforced.
- **Nothing to reuse.** No table held either group. A line binding's
  `hunt_group` type is a number's ringing of devices, not a group of
  extensions, so it was left alone. Two tables, journaled for sites
  (migration 189): `hunt_groups` (unique per tenant and number) and
  `pickup_groups` (unique per tenant and name, case aside), members as a
  JSON list; `fcp_core::pbx_groups` (`HuntGroupRecord`,
  `PickupGroupRecord`, `PbxGroupStore`, `DynStorage::pbx_group_store`).
  `fcp_pbx::record` converts both ways, so a group moved and read back
  runs as the file's did (unit-tested).
- **Whose.** A file hunt group in its own `tenant` if it named one, else
  the node's default tenant (`service.default_tenant_id`, sent with the
  records as C9b's queues are, else the store's, else nil); every file
  pickup group in the default tenant. Before C9c1 a tenant-less file hunt
  group served the nil tenant whatever the default, and pickup groups
  knew no tenant at all; now both serve the default tenant, and a pickup
  finds only its own tenant's ringing calls.
- **The move** (`Table::HuntGroups`, `Table::PickupGroups`), once per node
  and group, all or none per group: a group of that number (or name)
  already in the tenant stands, its differences named; a new hunt group
  whose number is taken (an extension, queue, parking lot, meeting room or
  another hunt group, `numbers::taken`), a new pickup group sharing a
  member with another of the tenant's, or a group failing its check
  (number of digits, `*`, `#`; a known strategy; members unique, not the
  group's own number; timeouts) refuses that key's move, and the node
  runs on its file and asks again at each poll. Hunt groups are now in
  `numbers::taken`, so an extension, queue, lot or room cannot take a
  hunt group's number either.
- **Runtime and live.** `PbxHandler` keeps hunt groups by tenant and number
  and pickup groups by tenant behind locks, replaced by `set_groups` (a
  hunt group whose configuration is unchanged keeps its round-robin
  place). The call manager's `pbx_groups` task loads every tenant's
  enabled rows over what its settings still hold of the file (the file's
  until moved, none after: compose drops them as drift) every
  `[pbx] groups_sync_secs` (new, live, 30) and at once on a settings
  change.
- **Two fixes the test found.** A hunt group had never rung a phone
  through a running call manager: it looked its members up at
  `sip:<member>@<node address>`, where nobody registers, and dialed the
  contact with its angle brackets (`<sip:…>`), which resolved as the host
  `invalid`. A member is now found by name or extension in the call's
  tenant (`registrations_of_named_user`) when the node's address has none,
  and dialed at `ring_plan::contact_uri`.
- **API and page.** `/api/v1/hunt-groups` and `/api/v1/pickup-groups`
  (list, create, get, `PUT` replacing whole, delete) under
  `extension_read`/`extension_manage`; 409 for a taken number, a pickup
  group's name or a shared member, 400 for a failed check; each change
  published as `system.config_changed`. A site's admin refuses them
  (`managed`). Operations › Hunt & Pickup Groups shows both.
- **Shipped files.** None had either group.
- **Proved** by `fcp-call-manager/tests/settings.rs`
  (`the_call_managers_hunt_and_pickup_groups_move_to_their_tables`: moved
  into the default tenant, drift on the beacon, the group's number ringing
  its member, its members changed in the admin ringing the new one, the
  same after a restart), `api_postgres`'s
  `a_nodes_hunt_and_pickup_groups_move_to_their_tables_once` and
  `hunt_and_pickup_groups_are_kept_and_checked`, the route matrix (both
  resources cross-tenant), and units in `fcp-core`, `fcp-pbx` and
  `fcp-api-core`.

**As built (C9c2, v0.25.769): account codes — moved, and enforced.**

> **Upgrade: codes in a file start blocking calls.** Until this release a
> call manager's `[pbx.cmc]` and `[pbx.fac]` were read and never acted on:
> no call was ever asked for a code. At its first start on this release a
> node moves them into its default tenant, and from then a call to a
> number they name is answered and asked for its codes, and **a wrong or
> missing code ends the call unplaced**. `[pbx.fac] enabled = true` with
> no `valid_codes` now refuses every call it names. Before upgrading,
> check every call manager's file: remove `[pbx.cmc]`/`[pbx.fac]` you do
> not mean, or set `enabled = false`; after it, Operations › Account
> Codes is where they are kept. (`docs/BACKUP_AND_RESTORE.md` §5.4.1.)

- **Three tables, journaled for sites** (migration 190):
  `account_code_policies` (a row per tenant: a `cmc` and a `fac` rule —
  enabled, the dialed-number patterns that ask, the code's digits),
  `client_matter_codes` (unique per tenant and code) and
  `authorization_codes` (unique per tenant and name, case aside). An
  authorization code is a credential: its `code` is sealed by the field
  cipher (it is in `SEALED_COLUMNS`, so the re-encrypt pass rewraps it),
  never returned by the API, and synced to a site opened over the link's
  mutual TLS and sealed again with the site's key, as identity providers'
  secrets are. It is sealed rather than hashed because a call checks the
  digits typed against every code of the tenant and the API refuses two
  codes with the same digits: a bcrypt hash per code (cost 12) would make
  both a linear walk of quarter-second checks. `fcp_core::account_codes`
  (`AccountCodePolicy`, `CodeRule`, `Required`, `ClientMatterCode`,
  `AuthorizationCode`, `authorizes` comparing in constant time,
  `AccountCodeStore`, `DynStorage::account_code_store`). The patterns are
  the file's: a number exactly, a prefix ending in `*`, or `_` with
  digits, `X` and `N`, now checked when written.
- **The move** (`Table::MatterCodes` for `pbx.cmc`,
  `Table::AuthorizationCodes` for `pbx.fac`), once per node and key, into
  the node's default tenant, all or none per key: every code is checked
  before anything is written. A rule the tenant has set already (on, or
  naming numbers) stands, its differences named; an unset one (the row the
  other key's move made) takes the file's. A matter code already there
  stands; an authorization code whose digits one of the tenant's has
  stands, and the others are named `fac-1`, `fac-2`, … (the next free), as
  the file named none. The digits are never in a refusal, a report line or
  a log. Whatever is left in the file is drift.
- **Where they are asked for.** The B2BUA, after feature codes, parking
  and the dial plan and before conferences, queues, flows and routing,
  reads the caller's tenant's policy for the dialed number: not for an
  emergency call, a carrier's, a site's, a relayed leg, or a leg the node
  placed to itself (a forward, which the class of service also spares). A
  policy that cannot be read refuses the call (503); an authorization code
  asked for when the tenant has none enabled refuses it (403). Otherwise an
  inline flow answers the call and its new `AccountCodes` node asks for
  the authorization code, then the matter code, each up to its digits or
  `#`, with the tenant's PIN policy's `attempts_per_call`; the codes never
  enter the flow's variables, which traces keep. Right codes authorize a
  one-time ticket (`fcp_sip::account_codes`, in process, ten minutes) and
  the flow's `Dial` places the call back into the node as
  `codes~<ticket>` from the caller's address; the node redeems the ticket
  at ingress (with its own-leg token), puts the number dialed back in the
  Request-URI and `To`, and routes it as the caller's call — class of
  service, trunks, caller ID — without asking again. Wrong codes end the
  call unplaced. A matter code is checked against the tenant's list, or,
  with none listed, taken at the rule's length.
- **Wrong guesses.** A wrong authorization code counts against the calling
  user as a wrong hoteling PIN does (`user_pin_locks`, the tenant's PIN
  policy's `max_failed_attempts` and `lockout_secs`); a locked user is told
  so and the call ends, and `/users/{username}/pin/unlock` lifts it. A
  right code clears the count. A caller who is no user of the tenant is
  limited to the attempts of a call.
- **On the record.** The leg to the number dialed is the record that is
  rated, and carries `custom_data.cmc` and
  `custom_data.authorization_code` (the code's name, never its digits);
  the caller's answered leg carries the same and names the ticket in its
  `to_uri`, which is not a number, so it is not rated twice.
- **`fcp-pbx`.** `PbxHandler::check_authorization_required`,
  `validate_fac`, `validate_cmc` and `AuthorizationRequirement` — never
  called — are gone; `codes.rs` converts the file's sections to records.
- **API and page.** `/api/v1/account-codes/policy` (get, `PUT`),
  `/api/v1/account-codes/matter-codes` and
  `/api/v1/account-codes/authorization-codes` (list, create, get, `PUT`,
  delete; an authorization code's `code` write-only and kept by a `PUT`
  that leaves it out) under `routing_rule_read`/`routing_rule_manage`;
  409 for a code or name taken (an authorization code's clash never names
  the digits), 400 for a failed check; each change published as
  `system.config_changed`. A site's admin refuses them (`managed`).
  Operations › Account Codes holds the policy, the authorization codes
  (shown as dots) and the matter codes.
- **Shipped files.** None set either section.
- **Proved** by `fcp-call-manager/tests/trunks.rs`
  (`a_call_the_policy_names_is_placed_only_with_its_codes`: a number not
  named goes straight to the carrier; a named one is answered, the right
  codes place it to the carrier with the record carrying the matter code
  and the code's name; a wrong code ends it unplaced and is counted; no
  code ends it unplaced), `api_postgres`'s
  `account_codes_are_kept_checked_and_never_shown` (every route) and
  `a_nodes_account_codes_move_to_their_tables_once`, the route matrix
  (both code resources cross-tenant), `fcp-storage-postgres`'s
  `a_tenants_authorization_codes_are_sealed_and_its_own` (the column
  sealed at rest), and units in `fcp-core`, `fcp-pbx`, `fcp-sip` and
  `fcp-api-core`.

**As built (C9d1, v0.25.770): header rules.** C9d is split: C9d1 moves
the header rules; C9d2 the signalling address lists into sign-in
security's rules; C9d3 SIPREC.
- **Platform rows.** The rules are the platform's, as the trunks that name
  them are: one table, `header_rules` (migration 191; id, name unique as a
  trunk matches it, priority, enabled, the whole rule as JSON), not
  journaled — a site keeps its own. The rule types moved from
  `fcp_sbc_core::hmr` to `fcp_core::header_rules` (re-exported), with
  `HmrRule::validate`; the store is on `TrunkStore`
  (`list_header_rules`, `get_header_rule`, `put_header_rule`,
  `delete_header_rule`).
- **Both nodes, one table.** The SBC's `[core.header_manipulation] rules`
  and the call manager's `[header_manipulation] rules` move to it
  (`Table::HeaderRules`), once per node, all or none: every rule is checked
  as a node compiles it (its patterns included) and two of one file with
  one name refuse the key's move. A rule of that name already there stands,
  its differences named. Only `enabled` stays each node's, as a setting.
- **Read with the trunks.** `TrunkSet::refresh` reads the rules with the
  trunks that name them (`TrunkSet::header_rules`, a change told to the
  trunk set's watchers); a node runs the stored rules and, of its file's,
  those whose names none has (`HeaderManipulationConfig::with_stored`) — the
  file's until they move, none after. The SBC's trunk watch and the call
  manager's (`live::spawn`) make the engine again when they change: on the
  call manager at once on `system.config_changed` (`header_rule`) or within
  `[trunk_routing] refresh_secs`, on the SBC within its 15 s trunk refresh.
  The SBC answers `GET /admin/header-rules` with the rules it runs.
- **What changes.** Each node ran its own file's rules; now every node runs
  the table's. Two nodes whose files had different rules under one name run
  the first node's to move (the second's difference is in its import
  report): settle it at System › Header Rules
  (`docs/BACKUP_AND_RESTORE.md` §5.4.1).
- **API and page.** `/api/v1/system/header-rules` (list by priority, create,
  get, `PUT` replacing whole, delete) for platform administrators, each
  rule listing the stored trunks that name it; 409 for a taken name, for
  renaming or deleting a rule a trunk names; 400 for a failed check,
  patterns compiled; each change published as `system.config_changed`.
  System › Header Rules edits conditions and actions row by row.
- **Shipped files.** None had header rules.
- **Proved** by `fcp-sbc/tests/settings.rs` (the SBC's rule moved, its file's
  drift, the rule run, a rule added at the admin run live),
  `fcp-call-manager/tests/settings.rs` (the call manager's moved with its
  groups) and `trunks.rs` (`a_stored_header_rule_runs_and_changes_live`: a
  stored rule a trunk names on its INVITE, one of a file rule's name in its
  place, an edit on the next call), `api_postgres`'s
  `header_rules_are_the_platforms_and_move_once` (every route, the checks,
  the trunks' hold, a tenant administrator refused, the move), and units in
  `fcp-core`, `fcp-sbc-core` and `fcp-api-core`.

**As built (C9d2, v0.25.771): access rules.** The SBC's
`[core.security] signaling_acl` and the call manager's `[security] acl`
move to sign-in security's table as **access rules**.
- **Not sign-in rules.** A sign-in rule is cluster-wide, any matching deny
  wins, and an allow *exempts* an address from blocking; an ACL is one
  service's, first match wins, and an allow only *admits*. Moving an ACL's
  allow into the sign-in rules would have exempted it, and its denies would
  have reached every service. So `sip_source_rules` gains a `service`
  column (migration 192; `sbc`, `call-manager`, or null for a sign-in rule
  as before). A rule naming a service is an access rule for that service's
  SIP port: a deny refuses the address there, an allow admits it and does
  nothing else. The admin hands the nodes' sign-in checks (through Redis)
  only the rules naming none, an automatic deny looks only at those, a
  block's covering rule is only one of those, and a site's sign-in rules
  come down from the cloud without touching the site's own access rules
  (`replace_source_rules` replaces `service IS NULL` alone).
- **The translation** (`fcp_sip::access_rules`). The table has no order: an
  address is decided by the most specific rule matching it, a deny before
  an allow of the same network, and one no rule matches is admitted. A
  file's list moves as `from_acl` makes it: an entry an earlier one
  contains is dropped (it could never decide), and a `Deny` default becomes
  a deny of `0.0.0.0/0` and `::/0` unless an entry covers the family
  already. Networks only nest or stay apart, so of the entries left that
  match an address each more specific one came first, and first match is
  most specific: the same decision for every address, held by a randomized
  test (3,000 lists of nesting networks in both families, 200 addresses
  each, both defaults, and the round trip). A list that denied an address
  still denies it; a default-deny list stays default-deny.
- **The move** (`Table::AccessRules`), once per node, all or none
  (`SignInSecurityStore::add_source_rules`, one transaction). The first
  node of a kind writes its list (each entry's description as its note);
  a later node's same list stands; a different one stands too, and the
  import report names what is only in its file and only in the table.
- **At the node.** `AccessRules::start` reads the service's rules from
  Postgres before any SIP port opens (the SBC and the call manager now
  carry the sign-in security store), keeps them, and saves them as
  `<node>.access-rules.json` beside the last-known-good settings file. If
  the table cannot be read at start, the node starts on that copy, logs it
  and fails a not-required `access_rules` check on its beacon until a read
  succeeds. With neither, it refuses to start if its list has moved
  ("moved to sip_source_rules … no saved copy") — never on no list once the
  list has moved — and starts on its file's list, said the same way, if it
  has not. The
  rules are read again on `system.config_changed` (`sip_source_rule`) and on
  a backstop: the call manager's `[trunk_routing] refresh_secs` with events
  through Redis, the SBC's 15 s. A failed read keeps what is held. The SBC's
  enforcement handler (403) and the call manager's `EdgeGuard` (a silent
  drop before parsing) check both lists: an address either refuses is
  refused.
- **The file's list.** Until the move is recorded it is the configuration's
  key, checked live as before. After it, the configuration drops the key
  (drift, on the beacon and the page) but a node taking its settings from
  the admin keeps the list its file held at start and goes on refusing what
  it refuses until it is removed from the file (`AccessRules::with_file`).
  That is the one exception to "drift is not applied", and it is what keeps
  a second node whose list differed from the table's from admitting what it
  refused. The `moved` state comes from the delivery
  (`SettingsClient::moved`).
- **The lazy store (v0.25.773).** As first built, "starts on the saved
  copy" was untrue: the SBC and the call manager connected to Postgres and
  ran its migrations before anything else, so a database down at start
  stopped them there. Both now open the store with
  `PostgresStorage::connect_lazy`. It tries the first connection, the
  migrations, the partitions and the key ring for at most five seconds; if
  that fails the node starts anyway, logs "PostgreSQL is not ready; starting
  without it and connecting in the background", and tries again every 1 s
  doubling to 10 s until "PostgreSQL reached: the schema is checked and the
  store is ready". Until then the store is **gated**: `pool()` hands out a
  pool closed at birth, so every query fails at once (no waiting out
  `acquire_timeout`) and nothing is served against a schema that has not
  been checked; the read replica is not used either, and with encryption
  configured nothing is sealed or opened until the key ring is loaded.
  **Migrations:** skipped while unreachable and run on the first
  connection, before the store opens. Only an unreachable database is
  waited out (no connection, a connection lost, none within the wait): one
  that answers at start and refuses — a schema from a later release, an
  edited migration, a key ring another KEK wraps — stops the node as
  before. One first reached in the background and refusing then keeps the
  store closed for good, logged at each try — the node never serves
  against a schema it refused. The other binaries still connect eagerly.
  What the two nodes read at start, and what each does without the
  database:
  - settings: the last-known-good file (C4), as before;
  - access rules: the saved copy, as above; fatal only when the list has
    moved and nothing is saved;
  - trunks, routing rules, hunt and pickup groups, registrations' cleanup,
    the trunk view, recording sizes: already read on a loop that keeps what
    is held on a failure, so they start empty (the file's trunks only) and
    fill on the next read once the database answers;
  - queues: the file's queues alone, the database's joining at the next
    sync; agents' saved state restored once the database answers;
  - system prompts: seeded once the database answers;
  - `[push]` keys sealed with the key ring: push starts once the database
    answers (a key that fails to open with the database up stays fatal);
  - everything else is read per call or per request and fails that call
    (a registration or call is refused 503 while the database is away, as
    `docs/CAPACITY_AND_SURVIVABILITY.md`'s primary watch already did).
  Nothing else is kept fatal. While the database is away the beacon's
  required `database` check fails, so `/ready` answers 503, and the
  `access_rules` check says the node is on its saved copy; both clear
  without a restart once a read succeeds, and the rules re-read pick up
  anything changed meanwhile.
- **What changes.** Every node of a kind runs one list: a node whose file
  had none now refuses what the first node's list refuses (stricter, never
  looser), and a table change reaches every node of the kind
  (`docs/BACKUP_AND_RESTORE.md` §5.4.1).
- **API and page.** `/api/v1/system/sign-in-security/rules` takes and shows
  `service` (400 for one without access rules); an access rule's change is
  published as `system.config_changed` and not handed to the nodes' sign-in
  checks. System › Sign-in security shows the access rules under their
  own heading, a card per service.
- **Shipped files.** None set `signaling_acl` or `[security] acl`.
- **Proved** by `fcp-sbc/tests/settings.rs` (the SBC's list moved, saved,
  drift, a source it denies refused 403 and another answered, a deny added
  at the admin refusing live, the moved rule deleted and the file's list
  still refusing), `fcp-call-manager/tests/settings.rs` (the call manager's
  moved, saved, drift, the denied source dropped, one added at the admin
  dropped live), `api_postgres`'s `access_rules_name_a_service_and_move_once`
  (the routes with `service`, the announcement, the sign-in rules handed
  without them, the move translated with a default deny, once per node, the
  same list standing and a different one named), and units in `fcp-sip`
  (the translation, the saved copy at start, no list after a move, the
  file's list alone when not moved). The lazy store is proved by
  `the_sbc_starts_without_its_database_on_what_it_saved` and
  `the_call_manager_starts_without_its_database_on_what_it_saved`: a node
  started with its Postgres cut (`fcp_testkit::cut::CutLink`) and the admin
  down, on its last-known-good settings and saved rules, refusing a saved
  deny, its `database` check failing and `/ready` 503; the admin back and a
  deny added, Postgres restored, the new deny enforced and the checks
  clear without a restart; then, the saved copy removed and Postgres cut
  again, the node exits naming the moved list and the missing copy.

**As built (C9d3, v0.25.774): SIPREC.** The SBC's `[core.siprec] servers`
and `rules` move to one table of the platform's, `siprec`.
- **Platform rows.** SIPREC is the SBC's own recording of the calls it
  carries toward recording servers, configured only on the SBC, and its
  rules match platform traffic (trunks by name, callers and callees by
  pattern); per-tenant rows would have had no tenant to file most calls
  under. So the rows are the platform's, as the header rules are, and not
  journaled: a site's SBC keeps its own. One table (migration 193): `id`,
  `kind` (`server` or `rule`), `name` (unique per kind), `enabled`,
  `priority` (a server's; 0 for a rule), the whole entry as JSON. The types
  moved from `fcp_sbc_core::siprec` to `fcp_core::siprec` (re-exported),
  with `RecordingServer::validate` and `SelectiveRecordingRule::validate`;
  the store is on `TrunkStore` (`list_siprec`, `get_siprec`, `put_siprec`,
  `delete_siprec`).
- **What stays a setting.** `policy` (`None`, `All`, `Selective`),
  `local_capture_enabled`, `recording_dir` and `recording_format` are each
  SBC's and restart keys as before. `[core.siprec]` no longer refuses a
  policy with no enabled server or a `Selective` one with no enabled rule:
  once they have moved the file has none. An SBC with a policy and no
  server says so at start and records nothing until one exists.
- **The move** (`Table::SiprecServers`, `Table::SiprecRules`), once per
  node and key, all or none, as C9a: each entry checked (a SIP URI, a
  direction, patterns compiled) and two of one name refused before any is
  written; one of an existing name and kind stands, its differences named
  ("settle it at System › SIPREC"); the file's are drift after.
- **At the SBC.** `siprec::Targets` holds what it records to and by: the
  rows and, of the file's, those of names no row of their kind has (the
  file's until they move, none after; `SiprecConfig::with_stored`). It is
  read before the recorder is made and again on `system.config_changed`
  (`siprec`) and every 15 s (`fcp_sbc_core::spawn_siprec_refresh`); a
  failed read keeps what is held. The SIPREC recorder and local capture
  share it, so a server or rule changed at the admin is used for the next
  call without a restart. The recorder is made whenever the policy is not
  `None` (it used to need a server at start). `GET /admin/siprec` on the
  SBC's health port shows the policy, servers and rules it runs.
- **API and page.** `/api/v1/system/siprec/servers` and
  `/api/v1/system/siprec/rules` (list, create, read, replace, delete;
  platform administrators, `system_config`); a name taken within its kind
  is 409, a server's id is no rule's (404). A change is announced as
  `system.config_changed` (`siprec`). System › SIPREC shows the servers
  and the rules in a card each.
- **Shipped files.** None set `[core.siprec] servers` or `rules`.
- **Proved** by `fcp-sbc/tests/settings.rs` (the SBC's server and rule
  moved, drift, the SBC running the table's, a server added at the admin
  taken live), `api_postgres`'s
  `siprec_servers_and_rules_are_the_platforms_and_move_once` (every route,
  the checks, a tenant administrator refused, a move refused whole, a
  move once with one standing), and units in `fcp-core`, `fcp-sbc-core`,
  `fcp-sbc` (the rows replacing the file's, rules recompiled) and
  `fcp-api-core`.

**As built (C9e, v0.25.775): push apps and speech providers.**
- **Push apps.** A call manager's or registrar's `[[push.apns]]`,
  `[[push.fcm]]` and `[push.relay]` are rows of `push_apps` (migration 194):
  an Apple team, a Firebase project, the one relay, each with its entry
  (`fcp_core::push::PushAppEntry`) and its secret — the `.p8` key, the
  service account's JSON, the link's token — sealed in `secret` and never
  returned. The table is not journaled: a site keeps its own (its apps
  without keys beside its relay), and the cloud's keys never leave it.
- **The move** (`Table::PushApps`), once per node and key, all or none. The
  node reads each `key_file` and `service_account_file` before it sends
  its records (`fcp_settings::content::inlined_files`): the admin cannot
  read a node's files, and the point is that the key ends in the database.
  A file the node could not read, an entry that does not check, or two
  entries for one team or project refuse that key's move. An app of that
  team, project or relay already there stands; its differences are named,
  a secret's as `secret`, never its value.
- **At the node.** `fcp_core::push::PushApps` holds the stored apps;
  `fcp_sbc_core::spawn_push_app_refresh` reads them in its own task — never
  before startup goes on — retried every five seconds until the first read
  lands, then on `system.config_changed` (`push_app`) and on a backstop
  (the call manager's `[trunk_routing] refresh_secs`, with events; the
  registrar's 15 s, which hears none). `[push]` as a node runs it is
  `with_stored`: every stored app, and of the file's those no stored one
  of its provider names (drift once moved, so none). A change makes the
  call manager's sender and its registrar's push answer again
  (`live::apply_push`) and the standalone registrar again; a sender that
  cannot be made leaves the one before. A woken app's registration is
  listened for on every call manager now, as an app may be stored at any
  time.
- **Lazy start (#564).** Nothing about push apps holds a node's start:
  a node whose database does not answer yet starts on its file's `[push]`
  (its sealed values waited for as #564 does) and takes the stored apps
  when the database answers; a read failing later keeps the apps last
  read.
- **The checks** (`PushAppEntry::validate`, and the whole as a node would
  run it through `PushConfig::validate`): an APNs app has topics and, with
  a key, a key id; a relay's URL is HTTP; a relay and keyed apps are never
  stored together (a site's apps are listed without keys beside its relay,
  the cloud's each have their key).
- **API and page.** `/api/v1/system/push-apps` (list, create, read,
  replace, delete), platform administrators only (`system_config`): a
  response says `has_secret`, a `PUT` without `secret` keeps it, an empty
  one clears it; 409 for a second app of a team, project or relay.
  System › Push Apps.
- **Speech providers.** The TTS server's `[[tts.providers]]` and
  `[stt.providers.<name>]` are rows of `speech_accounts` without a tenant
  (migration 195: `tenant_id` nullable, a `purpose` of `tts` or `stt` for
  exactly those rows, a name unique within its purpose), in the shape the
  file gave them: the entry (`fcp_core::speech::PlatformSpeechProvider`,
  its `type` the row's `kind`) in `settings`, its `api_key`,
  `secret_access_key` and `auth_token` sealed together in `secret`. A row
  without a tenant is in no site's journal, and no tenant's list or
  account lookup sees it.
- **The move** (`Table::SpeechProviders`): each entry read as the server
  reads it (`ProviderEntry` with a known `type`, or `SttProviderConfig`);
  one that does not read, or two of one name, refuse the key's move; a
  provider of that purpose and name already there stands, its differences
  named (`secrets`, never their values).
- **At the TTS server.** Providers are made at startup, as they always
  were: the server reads the stored rows once its database is open and
  makes every stored provider, and of the file's those no stored one of
  its purpose names (`config::with_stored`). A stored recognizer that
  cannot be made is skipped with a warning; one of the file's still
  refuses the start. A change at the admin is taken at the server's next
  start (the page says so); providers made live are later work.
  A server without `[storage] database_url` cannot read the rows, so it
  makes its file's providers, moved or not, rather than none.
- **API and page.** `/api/v1/system/speech/providers` (list, create, read,
  replace, delete; ids `speech-<uuid>`), platform administrators only: a
  response carries the entry without its secrets and `secrets_set`; a
  `PUT` leaving a secret out keeps it, an empty string clears it. The
  Speech page's Platform providers card, for platform administrators.
- **Not moved here.** `[stt] provider` on a call manager or voicemail
  server (a node's own recognizer, usually `remote` to the TTS server) is
  not in §2.9's table and stays per node.
- **Shipped files.** The compose stack's seed for the TTS server
  (`configs/settings/fcp-tts-server.toml`) names Piper; it moves at that
  server's first start. Until v0.25.889 the server's own file named it, and
  every later start warned of `tts.providers` as drift. No shipped file sets push apps.
- **Proved** by `api_postgres`'s
  `push_apps_are_the_platforms_their_keys_never_shown_and_move_once` and
  `speech_providers_are_platform_rows_their_keys_never_shown_and_move_once`
  (routes, checks, secrets kept and never shown, the moves once with
  differences named), `fcp-call-manager/tests/settings.rs`'s
  `the_call_managers_push_apps_move_to_the_table_and_follow_it` (a key
  file moved and sealed, drift, a push sent with the stored key, the app
  deleted and made again at the admin without a restart, a restart moving
  nothing), and units in `fcp-core` (`with_stored`), `fcp-api-core` and
  `fcp-tts-server` (`with_stored`).

**As built (C9f1, v0.25.776): platform webhooks and least-cost routes.**
C9f is split: C9f1 moves the call manager's `[events] webhooks` and the
SBC's `[core.lcr] routes`; C9f2 the DID routes and the gateway's E911
lists. Both C9f1 tables existed per tenant; migration 196 lets each hold
the platform's rows (`tenant_id` NULL) beside them, one per URL and one per
prefix and trunk. Neither is journaled (the journal skips rows without a
tenant): a site's call manager and SBC keep their own, as with platform
trunks, header rules and SIPREC.
- **Webhooks: who posts.** The file's webhooks were posted by each call
  manager from its own event bus — the raw event JSON, `X-FCP-Signature`
  when a secret is set, one task per URL. They still are: the call manager
  reads the platform rows (`WebhookStore::list_platform_webhooks`) and
  runs a dispatcher for each enabled one (`fcp-call-manager/src/
  platform_webhooks.rs`), and the file's to URLs no row has, until they
  move. It reads again on `system.config_changed` (`platform_webhook`),
  on a change to the file and every `[trunk_routing] refresh_secs`; a
  failed read keeps what runs. The events server's dispatcher, which
  delivers a tenant's webhooks with logs, rotation and replay, never sees
  a platform row (it lists by tenant), so the platform's do not change
  shape, and have none of those.
- **Webhooks: the row.** `fcp_core::platform_webhook::PlatformWebhook`
  (`pwh-<uuid>`): the URL (http or https, any host: the platform's own
  receivers are often private), event categories (the file's eleven, none
  meaning every event; an unknown one is refused, where the file warned
  and ignored it), enabled, a description and an optional secret, sealed
  as a tenant webhook's (`endpoint_json->>secret`, so the rewrap and
  re-encrypt already reach it) and never returned: the API says `signed`.
  A tenant's `/api/v1/webhooks` never lists or reads one.
- **Least-cost routes: the row.** `LcrRoute.tenant_id` is optional; a
  platform route names a platform trunk by id (`platform:<name>`). The move
  resolves the file's `trunk_name` to the platform trunk of that name,
  which the same import moved first (`core.trunks` precedes
  `core.lcr.routes`), and is refused whole if there is none. The table's
  prefix rule holds: a file prefix with `*` or `#` refuses the move. The
  cost is the file's `f64` read as a decimal.
- **At the SBC.** The trunk refresh already read every route
  (`list_all_lcr_routes`); `TrunkSet::set_tenant_lcr` now keeps the
  platform's apart (`platform_lcr`, versioned), and the router builds its
  platform table from them and, of the file's, those of a prefix and trunk
  no row has — rebuilt when the version moves, so a route changed at the
  admin is used within 15 s or at once on `system.config_changed`
  (`lcr_route`). Entries are keyed by trunk id where they were keyed by
  name. Only with `[core.lcr] enabled`: the call manager's router has LCR
  off and is unchanged. `SbcConfig::validate` no longer checks that the
  file's routes name its trunks (once moved, it has neither).
  `GET /admin/lcr/routes` on the SBC's health port shows the routes it
  runs, with `trunk_id`.
- **The move** (`Table::PlatformWebhooks`, `Table::LcrRoutes`), once per
  node and key, all or none, as C9a: every entry checked first; one of the
  same URL (or prefix and trunk) stands, its differences named — a
  webhook's `events` or `secret` (the secret never shown), a route's
  `cost_per_minute`, `priority` or `enabled`; the file's are drift after.
- **API and pages.** `/api/v1/system/webhooks` and
  `/api/v1/system/lcr-routes` (list — routes by `?trunk_id=` — create,
  read, replace, delete; platform administrators, `system_config`); a URL
  or a prefix and trunk taken is 409, a route's trunk must be a platform
  trunk, not a site's or a link's. A webhook's replace keeps the secret
  when none is sent and removes it on `""`. System › Platform Webhooks and
  System › Platform LCR.
- **Upgrading.** A node of an older release reading `lcr_routes` fails
  its trunk refresh on a platform row (it reads the tenant as required)
  and keeps the trunks it held: upgrade every node with a trunk set in
  one pass (`BACKUP_AND_RESTORE.md` §5.4.1).
- **Shipped files.** None set `[events] webhooks` or `[core.lcr] routes`.
- **Proved** by `fcp-call-manager/tests/settings.rs`
  (`the_call_managers_webhooks_move_to_the_table_and_follow_it`: moved,
  signed and its secret not shown, drift, a registration posted to it, one
  added at the admin posted to and the moved one disabled not, nothing
  moved again on restart), `fcp-sbc/tests/settings.rs` (the route moved
  naming the moved trunk, drift, the SBC's `/admin/lcr/routes`, a route
  added at the admin taken live), `api_postgres`'s
  `platform_webhooks_are_the_platforms_and_move_once` and
  `platform_lcr_routes_are_the_platforms_and_move_once` (every route, the
  checks, sealing, a tenant refused and blind to them, a move refused
  whole, a move once with one standing), and units in `fcp-core` and
  `fcp-call-manager`.

**As built (C9f2, v0.25.779): DID routes and the gateway's emergency
numbers.** No migration: both go to tables that exist.
- **DID routes: the number is the destination.** The IVR's `[flows]
  routes` (`did` → `flow_id`) and the voicemail server's `[voicemail]
  routes` (`did` → `mailbox_id`) become line bindings on the numbers they
  name — the destination the call manager already routes a number by: `ivr`
  with the flow, `voicemail` owned by the mailbox's owner (a mailbox is
  found by its owner, `get_mailbox_by_user`, and a mailbox that is not its
  owner's cannot be a number's destination). A route's `did` is the number
  in E.164, or its digits (seven or more) without the `+`; the number is
  made — active, in the destination's tenant — when `phone_numbers` has
  none. **Deviation from the design's wording:** the design said numbers
  "already have" destinations; a file route often names a number the
  database never held (the carrier sent it straight to the IVR), so the
  move makes the number rather than refusing it. A flow without a tenant is
  given its number's tenant (else the IVR's `service.default_tenant_id`,
  sent as the move's context), as `/flows/{id}/assign` would; a flow of one
  tenant and a number of another refuse. A voicemail route by a name the
  mailbox answers already (its id, its extension, its owner's SIP name or
  extension, its line's number) needs nothing and is named so. A name that
  is no number, a missing flow or mailbox, or one number twice refuse the
  key's move whole. A number bound already stands, the difference named
  (`ivr → flow menu-a`, `voicemail of <user>`).
- **At the IVR and the voicemail server** (`fcp_sip::number_routes`): every
  tenant's numbers bound `ivr` (or `voicemail`) are read in the node's own
  task — never waited on at start, tried every 5 s until the first read
  lands, then every 15 s (neither node hears `system.config_changed`; a
  line binding announces nothing) — and routed by their E.164 and their
  digits beside the file's routes (none once moved): to the binding's flow
  at the IVR, to the owner's mailbox flow (`vm-auto-<mailbox>`, held as
  the auto-discovered mailboxes' are) at the voicemail server. The table's
  wins over a file route of the same name; a number unbound is given back
  to the file's route of it or removed, unless something else (the node's
  `POST /…/routes`, a mailbox's own names) routed it since. A failed read
  keeps what was read. `/flows/routes` and `/voicemail/routes` show them.
  A number bound `voicemail` reached the voicemail server before by the
  call manager's CFNA with its number as the user part, and found no route
  unless it was a mailbox's own line: it does now.
- **The gateway's emergency numbers: the tenants' together.** The gateway
  serves every tenant and has no database; its `[e911]` lists said "these
  should cover every tenant's numbers". The admin now hands it every
  tenant's lists together with the defaults
  (`GET /internal/v1/emergency-numbers` by `[settings] node_token`,
  `EmergencyStore::list_emergency_number_lists`,
  `EmergencyNumberLists::of_every_tenant`), read by the gateway in its own
  task (`fcp_webrtc_gateway::emergency`: every 5 s until read, then 15 s;
  only when an admin delivers its settings) and classified by together with
  its file's lists — the defaults once moved. `/status` names them
  (`emergency.numbers`, `from_admin`). **Deviation:** nothing is written to
  `emergency_configs`: the gateway's list was a platform-wide superset, and
  copying it into every tenant's configuration would change what the call
  managers place as emergency calls for tenants that never dialled those
  numbers. The move (`e911.emergency_numbers`, `e911.test_numbers`,
  `e911.dial_prefixes`, each its own key) names, per entry, the default or
  the tenants whose list holds it, and refuses the key whole when an entry
  is in no tenant's list, for an administrator to give it to the tenants
  that dial it (Emergency › Configuration) or take it out of the file. A
  number the gateway flagged that no tenant's list held was never placed as
  an emergency call by the call manager anyway; refusing keeps the gateway
  refusing it to anonymous browsers until someone decides.
- **Upgrading.** An admin of an older release has no
  `/internal/v1/emergency-numbers`: the gateway warns and keeps its file's
  lists. Upgrade the admin first, as always.
- **Shipped files.** None set `[[flows.routes]]`, `[[voicemail.routes]]` or
  the gateway's `[e911]`.
- **Proved** by `fcp-ivr/tests/settings.rs`
  (`the_ivrs_routes_move_to_numbers_and_follow_them`: the number made and
  bound, drift, routed by E.164 and digits, a number bound at the admin
  routed and unbound not, routed again after a restart),
  `fcp-voicemail-server/tests/settings.rs`
  (`the_voicemail_routes_move_to_numbers_and_follow_them`, likewise to the
  owner's mailbox), `fcp-webrtc-gateway/tests/settings.rs`
  (`the_gateway_classifies_by_every_tenants_emergency_numbers`: drift, the
  tenants' numbers read, one added taken within seconds, a browser dialling
  it with no caller refused 403), `api_postgres`'s
  `did_routes_move_to_numbers_destinations_once` and
  `the_gateways_emergency_numbers_are_the_tenants` (every refusal written
  nothing, made and bound, the flow given its tenant, one bound standing
  with its difference, once), and units in `fcp-core`, `fcp-sip` and
  `fcp-webrtc-gateway`.

**C10 — Sites, D8 and the documents:**
- sites on the store, with the heartbeat's site view;
- D8 moved by hand, its files reduced to bootstrap;
- `docs/SINGLE-NODE-SETUP.md`, the compose README, the runbook and the
  operator guide rewritten around the page and the bootstrap;
- the `/api/v1/config` routes removed.

**As built (C10, v0.25.780).**
- **Sites on the store.** A site's admin keeps its own settings with the
  same store and page (§5, Q10 (a)); since C5–C8 its nodes and its link take
  them from it. What crosses the link now is the view: the heartbeat
  carries `configuration` (`fcp_core::SiteConfiguration`), the site's
  store version from its database (`SettingsStore::settings_version`) and,
  for each node whose beacon in the site's Redis reports settings, its
  applied version, source, pending restarts, drift and whether it is
  restarting (`SiteConfiguration::from_services`, built by the link's
  `configuration()` beside `services`). The cloud keeps it with the last
  heartbeat and shows it on `GET /api/v1/sites/{id}` and `/cluster/sites`
  (`SiteResponse.configuration`), and the Sites page has a Configuration
  column (the version, "N restarts pending") and a table per node in a
  site's detail, read-only: nothing on the cloud changes a site's
  settings, and no platform setting goes down wholesale; what the cloud
  dictates still goes down as before (sign-in security, the PIN policy,
  the platform relay). An older link sends none and the page shows a dash.
  Proved by `fcp-link/tests/configuration.rs` (a change saved in the
  site's store and a node at the site with a listener waiting, both on
  the cloud's site within seconds; nothing of the site's in the cloud's
  store) and a unit in `fcp-core`.
- **D8's files.** D8 copies the compose stack's bootstrap files and seeds,
  so its own additions were reduced: the call manager's provisioning URL a
  pin on `${D8_DOMAIN}` (a literal there would have been drift once
  imported, and never applied), the push apps appended to the call
  manager's seed rather than its file, the admin seed's addresses edited
  before its first import. `deploy/gcp-d8/README.md` says how a running D8
  is moved by hand: back up, `up.sh --secrets gcp`, what each first start
  imports, what to check on System › Configuration, and that a value
  resolved from the host at import (a URL with the VM's address, an
  absolute path) stays in the store across a restore to another machine.
- **The documents.** `docs/SINGLE-NODE-SETUP.md` (the guide),
  `deploy/docker-compose/README.md`, `docs/CLUSTER_OPERATIONS_RUNBOOK.md`
  and `docs/SITE_SETUP.md` describe each binary's file as its bootstrap and
  `[settings]`, the seed imported once, pins, drift, the page, restarts,
  the last-known-good file, `FCP_SETTINGS=bootstrap-only` and
  `--reset-setting`; the guide starts the admin first, since a node that
  never applied its settings waits for it.
- **`/api/v1/config` removed:** its seven operations, their permissions and
  contract entries, the UI's `config` endpoints and the Audit Log page's
  Config changes tab (the page's History has every change since C2a), and
  `api_postgres/config.rs`. **Deviation: `config_settings` and
  `config_audit_log` are kept,** with no migration. Nothing writes a
  service's section there any more, but three things still read the table:
  the admin's once-only import at its first start on a database from
  before C2b (dropping the table in the same release would lose an older
  deployment's settings before they are imported), `POST
  /system/settings/import` with `from = config_settings`, and the admin's
  record of the realm its stored SIP hashes were made in (`sip_realm`,
  `admin`/`sip`), which moves to its own place before the table can go.
  Compliance's subject export and erasure still read `config_audit_log`
  for a tenant's old rows. Dropping both is a contraction for a later
  release (`scripts/check-migrations.sh`).

The project is complete: every binary takes its settings from the store,
content is in its own tables, and the files are bootstrap.

### After C10: the old tables

Dropped in two releases, as a contraction must be
(`docs/BACKUP_AND_RESTORE.md` §5.1).

- **v0.25.782: read by nothing but the once-only import.** The realm the
  admin's stored hashes were made in moved to `sip_hash_realm` (migration
  197, copied from `admin`/`sip`/`_system`), read and written through
  `SettingsStore::recorded_sip_realm`/`record_sip_realm`;
  `sip_realm::resolve` takes the call managers' realm from the settings
  store alone (the old `call-manager`/`registrar` row is there since the
  import). `fcp_core::config_store` keeps `ConfigEntry`, a one-method
  `ConfigStore` (`config_settings_rows`) for the admin's import at its
  first start, and `is_node_key`/`split_section`; the watcher, the seed
  reconciliation, `load_section` and the poll loop are gone, and so is
  `ApiState::config_store`. `POST /system/settings/import` refuses `from =
  config_settings`. Subject export and erasure lost the `config_changes`
  class (`config_audit_log`): the history goes with the table (agreed
  2026-12-11).
- **v0.25.783: dropped.** `config_settings` and `config_audit_log`
  (migration 198, with 184's sequence and functions), the admin's
  once-only import with them (`import_config_settings_once`,
  `ImportSource::ConfigSettings`, `plan_config_rows`, `CONFIG_SECTIONS`,
  `Unit::shared_row`, `fcp_core::ConfigStore`); the migration refuses a
  database whose `_system` rows were never imported, naming v0.25.782.
  `fcp_core::config_store` keeps `is_node_key` and `split_section`.
  Proved by `fcp-storage-postgres/tests/old_config_tables.rs` (197's copy,
  198's refusal and drop) and `fcp-admin/tests/settings_cli.rs` (the
  tables gone after a start).

## 8. Questions

Each has a recommendation.

**Q1. What stays bootstrap?**
- (a) Only what reaches the database and identifies the node (§2.3), with
  listeners, ports and TLS paths as per-node restart settings, pinnable.
- (b) Listeners, ports and TLS paths stay bootstrap too.

*Recommended: (a).* It is what "every single item" asks. Pins keep (b)'s
safety where a deployment wants it, and compose keeps pinning them.

**Q2. The file after the import?**
- (a) Import once; afterwards a non-bootstrap key in the file is drift,
  reported and not applied.
- (b) As today, a key changed in the file wins at the next start.
- (c) The file is ignored after import, silently.

*Recommended: (a).* (b) leaves two places to edit and is how the conference
watcher reverts administrators. (c) hides mistakes.

**Q3. Environment overrides?** Keep them as pins that always win, shown on
the page. *Recommended: yes.* Containers depend on them.

**Q4. How does a node get its settings?**
- (a) From the admin, told of changes by the version on Redis on the beacon
  tick.
- (b) Each node reads the database itself.

*Recommended: (a).* One path for the four binaries with no database, with
validation and secret opening in one place. The last-known-good file means
the admin is never on the call path.

**Q5. Keep a last-known-good file with secrets in it** (mode 600, beside the
node's state), so a node restarts while the admin is down? *Recommended:
yes.* It holds what its TOML holds today. Without it, an admin outage would
stop any node that restarts.

**Q6. Layers:** platform, service, node, then pins. Add region or site
layers later if needed. *Recommended: yes.*

**Q7. Drain and restart from the page?** A node drains and exits for its
supervisor to start it again, one node at a time. This reverses
`docs/SERVICES.md` §5, which says there is no restart button. *Recommended:
yes.* Otherwise every restart-only change needs a shell on each host.

**Q8. Storage:** one row per key rather than per section. *Recommended: per
key*, for history, sealing and concurrent edits.

**Q9. Content in files** (§2.9): own tables and pages, rather than settings
values. *Recommended: own tables.* They are edited one item at a time,
belong to tenants, and some already have tables they duplicate.

**Q10. Sites:**
- (a) Each site manages its own settings; the cloud sends only what it
  dictates, as today.
- (b) The cloud manages every site's settings remotely.

*Recommended: (a)* for this project. (b) is a later project if it is wanted.

**Q11. Keys never read:** accepted with a warning for one release, then
refused. *Recommended: yes*, so upgraded files keep starting.

**Q12. Order:** C0 first, as its own PR now, because it fixes live hazards
whatever the rest becomes. *Recommended: yes.*

**Q13. Secrets in the store:** sealed with the ring there is, or given as a
secret-manager reference resolved where used. *Recommended: both*, as K5
allows for TOML today.

**Q14. Live versus restart:** mark each key honestly as it moves (C5–C8), live
where the component can be rebuilt safely: limits, timers, rules, features.
Anything that binds a socket, sizes a pool or picks a device needs a
restart. *Recommended: yes.* Converting more to live later is a key at a
time, with no change to the model. *Agreed, with live as the default and
pending restarts documented and alerted (§2.6).*
