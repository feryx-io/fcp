# Live settings

Status: **agreed 2026-12-11** on every recommendation (§8). L0a (v0.25.785) gave every restart setting its reason: §3.4 is as counted.

The configuration project (`docs/CONFIGURATION_IN_DATABASE.md`, C0–C10) moved
every setting into the admin's store and applies a change to the nodes within
a beacon tick. A setting marked `restart` is not applied, though. The node
records it as pending and keeps running on the old value until an operator
uses **Drain and restart**. This project makes as many of those settings live
as can be done safely. What must stay restart-only gets a reason from a short,
closed list, and CI enforces that list.

## 1. What is restart-only today

From `docs/SETTINGS.md` at v0.25.781, the catalog's 1,357 rows are:

| Apply | Rows |
|---|---|
| live | 542 |
| **restart** | **473** |
| bootstrap | 168 |
| never read | 141 |
| content | 33 |

The 473 restart rows are **314 distinct keys** read by sixteen binaries. The
figure of "about 61" given when C10 closed was the call manager's count
alone. By binary:

| Binary | Rows | Binary | Rows |
|---|---|---|---|
| conference | 65 | ivr | 25 |
| admin | 62 | presence | 23 |
| call manager | 61 | link | 18 |
| events | 50 | tts | 12 |
| webrtc gateway | 42 | registrar | 11 |
| sbc | 32 | jobs | 10 |
| voicemail | 27 | api gateway | 5 |
| media | 27 | backup | 3 |

Each row's description says why it is restart. The 151 distinct reasons fall
into a few kinds:

| Kind | Rows | Examples |
|---|---|---|
| A component made at startup | ~197 | the media manager's TTS, recorder and hold music; the speech service; the notifier's channels; the webhook sender; the address validator; PSTN providers; the call-manager clients; the events client; the routing service; `default_tenant_id` handed to every component |
| A task started at startup | ~69 | the CDR spool's shipper, the retention, services and subject-request sweeps, the event bridge, the trunk refresh, recording cleanup, the inter-node trunk tasks |
| A socket bound at startup | ~85 | `http.bind_address`, `sip.*_bind`, `health.bind_address`, `bfcp_bind`, `link.bind`; `sip.local_ip`, `local_uri`, `media.public_ip`; RTP port ranges; the SIP per-source limiter |
| Cluster membership | ~48 | `cluster.enabled`, heartbeat interval and TTL, `region`, `secret`, `advertised_address`, `public_url`, lease TTLs |
| A pool or spool | ~42 | `storage.max_connections`, `acquire_timeout_secs`, `max_replica_lag_secs`; the CDR spool's `segment_bytes`, `fsync_interval_ms`, `spool_dir` |
| A TLS identity | ~24 | listener certificates and keys, client-certificate checks, a node's outbound identity, the link's |
| A directory | ~30 (within the above) | recordings, prompts, greetings, exports, the TTS cache |
| A device or thread pool | 4–6 | `video_device`, `video_codec_threads`, XDP, the video benchmark |
| A lifeline (C8b, §2.8) | 4 | the admin's `api.auth_token`, `auth_enabled`, session signing keys |

Most of the first two kinds are restart only because the code was written to
build things once. C5–C8 made each binary's cheap reads live, and left the
rebuilds. Nothing about these settings needs the process to start again.

## 2. What "live" means

A live change applies **to what starts after it**. What is already running
finishes on the value it started with:

- a call keeps its media ports, its recorder and its TTS voice;
- a TLS connection keeps the certificate it was handshaken with;
- an HTTP request in progress finishes on the listener that took it;
- a CDR segment being written is closed under the old size;
- a sweep that is running finishes its pass.

This is how `[admission]`, the header rules and the B2BUA's per-call settings
already behave. The catalog says it explicitly, because "live" otherwise reads
as "this call changes now" (§3.1).

## 3. The model

### 3.1 The catalog says how and why

`fcp_settings::catalog::Apply` gains detail on both sides:

- **`Live(Takes)`**, where `Takes` is `AtOnce` (read per use) or `ForNew`
  plus what is new: calls, connections, requests, rooms, records or passes.
  `docs/SETTINGS.md` and System › Configuration show "live, for new calls".
- **`Restart(Why)`**, where `Why` is a closed enum:
  - `Socket` — a SIP address or listener that phones, peers or dialogs hold;
  - `Pool`;
  - `Directory`;
  - `Device`;
  - `Lifeline`;
  - `Counting` — how calls are counted across the cluster;
  - `Store` — where state lives.

  The free-text reason stays as the description.

A catalog test rejects a `restart` key without a `Why`. Adding a new restart
key then means choosing one of the seven, so restart can no longer be chosen
for convenience (§2.6 of the configuration design said this, but nothing
enforced it).

### 3.2 Four shared mechanisms

These are written once in `fcp-settings` and `fcp-core`, and each binary uses
them.

1. **A slot for a component** (`fcp_settings::Slot<T>`, an `ArcSwap`).
   - It is built from its section and built again when that section changes.
   - Users `load()` it each time they use it and keep the `Arc` for as long
     as their work lasts. A call holds the media manager's TTS from its
     start, for example.
   - The old component is dropped when its last user lets it go.
   - A rebuild that fails, such as a provider refusing the new key, leaves
     the old component in place. The error goes on the beacon the same way a
     refused configuration does now.
   - Covers the ~197 component rows.
2. **A supervised task** (extending `respawn`). The task gets a cancellation
   token, finishes the item in hand, and starts again on the new section.
   Covers the ~69 task rows. Two cases need more than that:
   - **CDR spool's `spool_dir`.** A new spool is opened in the new directory.
     The shipper ships the old one until it is empty, then closes it, so no
     record is stranded.
   - **`cdr.sink`.** It changes where the shipper sends from the next batch
     on.
3. **TLS identities that reload** (`fcp_core::tls::Reloading`). Every TLS
   server and client configuration becomes a swappable rustls config.
   - siphon-rs already has `run_tls_with_swappable_config` for SIP. HTTP
     listeners and the link use a `ResolvesServerCert`. Outbound identities
     use a `ResolvesClientCert`.
   - The config is built again when the paths change, **and when the files
     at those paths change**. Each beacon tick compares the files' modification
     time and SHA-256, so a renewed certificate (certbot, cert-manager, the
     compose `certs` service) takes effect without anyone touching settings.
     This is the case operators hit most often.
   - New connections get the new identity; established ones keep theirs.
4. **Membership that rejoins** (`fcp_cluster`). On a change to `enabled`,
   heartbeat interval or TTL, `region`, `advertised_address` or `public_url`,
   the node writes a fresh heartbeat under the same node id with the new
   values. It does not leave first, so the node is never absent from the
   cluster.
   - Registries take their TTLs per write.
   - `cluster.secret` gets a companion, `cluster.previous_secrets`, accepted
     but never sent. That lets a rotation roll through the nodes without the
     cluster's control refusing nodes that have not taken the new secret yet.

### 3.3 Sockets: HTTP rebinds, SIP stays restart

- **HTTP, health, BFCP and the link's listeners rebind live.**
  1. The new address is bound first. If that fails, for example because the
     port is in use, the old listener stays and the error goes on the beacon.
  2. Both listeners serve for a grace period of 30 s.
  3. The old listener stops accepting and its open requests finish.

  The admin's own `api.bind_address` stays a lifeline (§2.8): moving the
  address the operator is using is exactly the kind of mistake the lifelines
  exist to prevent.
- **SIP binds, `sip.local_ip`, `sip.local_uri` and `media.public_ip` stay
  restart (`Socket`).** Phones register their contact against the node's
  address. Dialogs in progress carry it in Record-Route and Contact. Peers
  and SRV records name it. Rebinding in place would leave every registration
  and dialog pointing at an address nothing listens on, so the change needs
  the drain that Drain and restart already does. This is Q1.
- **`sip.max_messages_per_source` becomes live** with a siphon-rs release
  that makes the transport's limiter settable. Today siphon-rs sets it once,
  before the first packet.
- **RTP port ranges become live for new calls** with a forge-media release in
  which forge-rtp's `PortPool` can be given a new range. Ports in use stay
  allocated until their calls end; new allocations come from the new range.
  Without that release they stay `Restart(Socket)`.

### 3.4 What stays restart, and why

| Why | Keys | Rows (L0a) |
|---|---|---|
| `Socket` | SIP binds, `local_ip`, `local_uri`, `public_ip` | 48 |
| `Pool` | `storage.max_connections`, `acquire_timeout_secs` (Q4) | 12 |
| `Directory` | recordings, prompts, greetings, exports, queue audio, TTS cache, announcements, the media server's base and jail (Q3) | 25 |
| `Device` | `video_device`, `video_codec_threads`, `video_benchmark_seconds`, the XDP socket | 6 |
| `Lifeline` | the admin's four, plus `api.bind_address` | 5 |
| `Counting` | `cluster.lease_tenant_calls`, `lease_trunk_channels` (Q9) | 2 |
| `Store` | `storage.registration_backend`, `events.use_redis`, Redis key prefixes (Q9) | 7 |
| `NotYetLive` | everything L1–L5 make live | 368 |

**105 rows stay restart and 368 become live** (the estimate before L0a was
150 and 320). The B2BUA's and admission's sections, live already, are marked
live for new calls (171 rows). Notes on three of the rows above:

- **`max_replica_lag_secs`** is a threshold. It is read on each health check,
  so it becomes live; the reason "the replica is set up with it" is a detail
  of the current code, not a constraint.
- **Directories stay restart** because the files are under the old path.
  Changing it means moving a volume, and that happens with a restart anyway.
- **Video's budget** (`video_egress_mbps`, `video_budget_headroom`) becomes
  live; only the benchmark and the device stay restart.

### 3.5 Feature switches

The following become live:

- `pbx.enabled`, `queue.enabled`, `presence.enabled`, `registrar.enabled`;
- `link.enabled`, `tts.enabled`, `health.enabled`;
- the size check and the session reaper.

Switching one on builds the component in its slot. Switching one off empties
the slot: new requests find no component, and what is in flight finishes.
For example, a queued caller stays in the queue until answered or abandoned
(Q8).

## 4. Proving it

- **Every live key is taken.** One generic test runs per binary, using the
  `tests/settings.rs` each binary already has. For every key the catalog
  marks live, it saves a changed, valid value through the store and checks
  that the node takes it with nothing pending, no error on the beacon, and
  still serving. The catalog makes the values: the next integer, a flipped
  switch, a second URL from the same stand-in.

  This catches a live key whose change the binary refuses, fails on, or
  holds back. A key the binary reads only at startup and then ignores looks
  the same as one it applies, so it does not prove the value has an effect:
  the tests of each mechanism do.
- **Each mechanism has a test of its effect**:
  - a certificate renewed on disk is presented by the next handshake, while an
    established connection keeps the old one;
  - HTTP is answered on the new port and the old one closes after the grace
    period;
  - a node's new region shows on its member record while it stays a member
    throughout;
  - `cluster.secret` rotates through two nodes with conference control
    working at each step;
  - a webhook timeout, a TTS voice or a notifier channel changed between two
    calls is used by the second call;
  - a changed `spool_dir` loses no record;
  - a failing rebuild keeps the old component.
- **Restart reasons**: the catalog test of §3.1.

## 5. Phases

| Phase | What |
|---|---|
| **L0** | L0a (v0.25.785): the catalog: `Live(Takes)` and `Restart(Why)`; SETTINGS.md and the page showing both; the closed-list test; every current restart key given a `Why` (most marked "to be made live", which L1–L5 clear). L0b: the generic "every live key is taken" test, run per binary. |
| **L1** | TLS that reloads (§3.2.3), on every TLS listener and client in every binary, with the file watch. The single most useful phase, so it comes first. |
| **L2** | `Slot<T>` and the supervised task; the call manager (media manager parts, TTS, STT, PBX/queue/presence/registrar switches, routing service, trunk refresh, CDR spool and sink, `default_tenant_id`, replica lag, registration cache TTL). |
| **L3** | Conference (bridge for new rooms, speech, recording tasks, video budget, trunk tasks), IVR, voicemail, media server, WebRTC gateway. |
| **L4** | Admin (validator, PSTN providers, call-manager and events clients, sweeps and runners, the link's listeners, webhook sender, speech), events server, jobs, link, TTS server, backup, API gateway, SBC, presence server, registrar. |
| **L5** | Membership that rejoins and `cluster.previous_secrets`; HTTP, health, BFCP and link rebinding; the SIP limiter (a siphon-rs release); RTP ranges for new calls (a forge-media release). |

Each phase ends with its binaries' rows re-marked in the catalog,
`docs/SETTINGS.md` regenerated, and the restart count it leaves in the PR
description.

## 6. Out of scope

- Moving a node's SIP address without a restart (Q1). Drain and restart
  remains the way to do that.
- Resizing a database pool in place (Q4).
- Hot-swapping a GPU device or the XDP socket.
- The admin's lifelines, which stay restart by design (§2.8).

## 7. Risks

- **Two of something at once.** During a rebuild the old and new components
  briefly coexist: two webhook senders, two spools, two listeners. Each
  mechanism defines which one owns new work, and the tests of §4 cover the
  handover.
- **A rebuild that half fails.** A slot only swaps after the new component
  has been built completely. A task only stops after its replacement could be
  configured.
- **Memory.** An old component lives as long as its longest user, for
  example the hold music of a call parked for an hour. That is bounded by
  call length and is no worse than today's restart, which keeps nothing.

## 8. Questions

| # | Question | Recommendation |
|---|---|---|
| Q1 | SIP binds, `local_ip`, `local_uri`, `media.public_ip`: live or restart? | **Restart** (`Socket`): phones, dialogs and peers hold the address; Drain and restart is the right tool. |
| Q2 | Live means "for what starts next", with in-flight work keeping the old value? | **Yes**, and the catalog says which (`ForNew`). |
| Q3 | Directories: live for new writes, or restart? | **Restart** (`Directory`): the files are in the old one, and moving a volume restarts anyway. |
| Q4 | Database pool size: swap the pool, or restart? | **Restart** (`Pool`): stores clone the pool everywhere, and the size is rarely changed. |
| Q5 | Watch certificate files for renewal, not only setting changes? | **Yes**, on the beacon tick, by modification time and SHA-256. |
| Q6 | `cluster.secret` rotation via `cluster.previous_secrets`? | **Yes**, accepted but never sent. |
| Q7 | Enforce restart reasons as a closed list in CI? | **Yes**. |
| Q8 | A feature switched off with work in flight? | In-flight work finishes; new work finds the feature off. |
| Q9 | `registration_backend`, `events.use_redis` and lease counting? | **Restart** (`Store` and `Counting`): switching them under running calls loses or miscounts state. |
| Q10 | The RTP range and the SIP limiter need submodule releases. Include them? | **Yes**, in L5; until then they stay `Restart(Socket)`. |
| Q11 | The admin's `api.bind_address`? | **A lifeline**: restart, like the other four. |
| Q12 | Phase order? | **L0, L1 (TLS), L2, L3, L4, L5.** |
