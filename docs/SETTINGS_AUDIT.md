# Settings audit: unread keys and restart keys

**Status:** agreed 2026-12-13 on every recommendation (D1–D11, Q1–Q3). Complete 2026-12-14: U1–U5 merged (v0.25.805–811), then the upgrade defect U4 caused fixed and guarded (v0.25.813–817, §8). Released as v0.25.814.

**Context:** v0.25.803 finished configuration in the database (`docs/CONFIGURATION_IN_DATABASE.md`) and live settings (`docs/LIVE_SETTINGS.md`). The catalog classes 141 rows as *never read*. Its rule was "accepted with a warning for one release, then refused", and that release has shipped.

Before refusing any of those keys, each one was checked for whether it hides a missing feature. The 289 *restart* and *bootstrap* rows were also checked: unlike live rows, nothing proved they are read at all.

**The owner's rule (2026-12-13):** implement the real gaps first, then delete the redundant keys, then clean up.

## 1. What was checked

Every row was read against main at v0.25.803 (6b2e54a0), with siphon-rs v2026.12.13.1 and forge-media v2026.12.13. Nothing was built or run, so each finding below cites the code. The bugs in §2 need a failing test before they are fixed.

| Set | Rows | Distinct settings | Result |
|---|---|---|---|
| Never read | 141 | 71 | implement 15, decide 13 (in 11 questions), delete the rest (§3–§5) |
| Restart | 121 | — | 3 to fix (§6) |
| Bootstrap | 168 | — | 5 to fix (§6) |

The B2BUA block appears five times, which is why 141 rows are only 71 distinct settings:
- as `core.b2bua.*` on the SBC;
- as `b2bua.*` on the call manager, conference, IVR and voicemail.

All five run `fcp_sip::SipMessageHandler`.

## 2. Bugs found on the way

These are not about settings, but the audit found them and they come first.

1. **Transfers bypass class of service (possible toll fraud).**
   - When a node carries out a REFER (`execute_refer`, `fcp-sip/src/handler.rs:14976`), it only parses the target.
   - The new leg's caller is the transferred party. For an external caller, no class applies (`handler.rs:18727`).
   - So a user barred from international calls can transfer an inbound caller to an international number.
   - A REFER from a trunk leg is carried out the same way. API `transfer_call` (`:20469`) has no check either.
   - Relay mode (`[b2bua.transfer] execute = false`) is not affected: the phone's new INVITE is checked as its own call.
   - **Fix:** check the referrer's user, or for a referrer that is no user the transferee's, as `forward_allowed` does. When neither is a user, carry out only a transfer to somewhere internal. Answer 403 with a Reason header.
   - This is what `b2bua.transfer.validate_refer_to` names (§3).
2. **No loop protection.**
   - Every B-leg gets a fresh `Max-Forwards: 70`. The inbound value is never decremented, and no 483 exists anywhere.
   - A loop is never stopped by hop count. Examples: call manager → `cloud_edge_uri` SBC → call manager, or two misrouted nodes.
   - **Fix:** B-leg Max-Forwards = min(inbound − 1, `max_forwards`), and 483 at 0. The INVITE path can do this through `InviteOptions.filter`, which is already used at `handler.rs:8940`, so siphon-rs needs no change. Loopback legs (transfer runs, forwards, find-me) carry it too.
   - This is `b2bua.max_forwards` (§3).
3. **The REFER policy checks every transfer as blind** (`handler.rs:12690`, `:12718`). As a result, `AttendedOnly` refuses attended transfers and `BlindOnly` allows them.
4. **Presence per-AOR limits run at the per-address rate.**
   - Each presentity is limited to the per-IP rate (`fcp-sip/src/presence.rs:1351`, `:1438`). That is 20 SUBSCRIBEs a minute across all of its watchers.
   - So phones with BLF keys that reboot together get refused.
   - The catalog calls `presence.{subscribe,publish}_rate_limit_per_aor` never read. In fact the wrong value is enforced in their place.
5. **The SBC's NAT address is fixed at start.**
   - `core.nat.external_ip` is only used if `nat.enabled` was on at startup.
   - `nat.enabled` is live, so turning it on later advertises the local address until a restart.
6. **The admin's `storage.max_connections` is never applied.**
   - The admin builds its pool from its file (`fcp-admin/src/main.rs:356`) before its settings client starts (`:418`), and never builds it again.
   - A stored value shows as "pending restart" forever.
7. **Three unbounded or wasteful paths:**
   - The events server's per-WebSocket channel is unbounded, so a slow client grows memory.
   - The API gateway opens a new Redis connection for every cache read and write.
   - `MediaPreferences.preferred_codecs` is never read.

## 3. Implement

The default keeps today's behaviour unless the default column says otherwise.

| Setting | Where | Today | Implementing | Effort | Default |
|---|---|---|---|---|---|
| `b2bua.transfer.validate_refer_to` | all B2BUAs | target parsed only (§2.1) | class check on node-run and API transfers, 403 | M | **on** (new; release note) |
| `b2bua.max_forwards` | all B2BUAs | always 70, never decremented (§2.2) | min(inbound − 1, setting), 483 at 0 | M | 70, with decrement (new) |
| `registrar.min_expires` | registrar, call manager | hard-coded 60, too short raised silently (`fcp-sip/src/registrar.rs:880`) | 423 Interval Too Brief with `Min-Expires`, as RFC 3261 §10.3 says; live | S | 60 (423 is new) |
| `registrar.max_expires` | registrar, call manager | hard-coded 86400 | the cap from the setting; push bindings keep their own | S | 86400 |
| `registrar.default_expires` | registrar, call manager | hard-coded 3600 | from the setting, within min..max | S | 3600 |
| `presence.subscribe_rate_limit_per_aor`, `presence.publish_rate_limit_per_aor` | call manager, presence | the per-IP rate used per AOR (§2.4) | their own values per AOR | S | catalog's |
| `presence.max_subscriptions` | presence | nothing | a total watcher limit, 503 + Retry-After; live | S | **0 = none** (not the catalog's 10000) |
| `websocket.max_message_size` | events | nothing (tungstenite's 64 MiB) | `max_message_size`/`max_frame_size` per upgrade; bounded channel (§2.7) | S | 1 MiB |
| `service.shutdown_timeout_secs` | media, WebRTC gateway | only logged; a stop can wait forever on open WebSockets | timeout around serve after the signal, as the conference server does | S | 30 |
| `redis.connection_timeout` | API gateway, jobs | nothing; the gateway connects per request (§2.7) | one `ConnectionManager` with connection and response timeouts | S | 5 s gateway, 30 s jobs |
| `media.codecs` | call manager, IVR, voicemail | the engine's set | a node allow and order list after the trunk intersection and on answers the node makes | M | **empty = all** (not PCMU/PCMA) |
| `calls.call_timeout_seconds` → `calls.max_call_duration_secs` | call manager | nothing | a maximum call duration through the balance watchdog, generalised | M | **0 = none** (not 60) |
| `core.metrics.per_source_ip_metrics`, `core.metrics.max_source_ip_entries` | SBC | built but never switched on: `main.rs:376` calls `new()` | `new_with_config`; restart | S | off, 10,000 |

## 4. Decide

These are owner questions; each row gives a recommendation.

| # | Setting | Question | Recommendation |
|---|---|---|---|
| D1 | `b2bua.transfer.max_transfer_depth` | Cap how many times one call can be transferred? Human chains reach 3–5. | Implement, default 0 = unlimited. Max-Forwards stops machine loops. |
| D2 | `core.security.max_tracked_sources` | siphon-rs refuses any new source after 100,000 in 5 minutes, with 429 (`sip-ratelimit/src/lib.rs:554`). Make the cap settable (needs a siphon-rs release)? | Implement, default 100,000. A busy SBC under a scan can hit it. |
| D3 | `core.security.media_acl` | Drop RTP from addresses outside a list, such as a carrier's media ranges? Needs a forge-media filter checked per packet. | Delete: strict latching and SRTP are the better defences. |
| D4 | `core.nat.xdp_*` (SBC), `media.xdp_*` (media server) | Build the AF_XDP fast path into the images? Today it is compiled out, and nothing measured needs it. | Delete both sets. |
| D5 | `core.stir_shaken.signing_cert_path` | Have the SBC check the certificate it advertises: the key matches, and expiry warnings? | Implement as a check when set, otherwise unset. Delete the call manager's copy. |
| D6 | `core.transports` | Let an SBC refuse plaintext UDP/TCP, for a TLS/WSS-only edge? siphon-rs already takes optional binds. | Implement, default `[udp, tcp]`. |
| D7 | `presence.federation` | Offer presence across domains, or delete the unfinished `federation.rs`? | Delete. It is a project of its own if wanted. |
| D8 | `cors.allow_credentials` | Let a browser app on another origin call through the gateway with cookies? | Delete. Tokens, not cookies, cross origins. |
| D9 | `flows.audio_path` | Keep bare file names in Play nodes, resolved against a node directory, or managed prompts only? | Delete. |
| D10 | `media.public_ip` | Should the standalone media server's WebRTC API work behind NAT without the client naming the address? Needs forge-media. | Delete. |
| D11 | `conference.enable_vad` | VAD-gated mixing, mixing only the talkers, as a forge-mixer feature? | Delete. Detection is always on for speaker indication. |

## 5. Delete

The behaviour is fixed and correct, or another setting does the job. Each key is refused at start after a release with the upgrade note. The replacement column names what an operator uses instead.

| Setting | Where | Replacement or reason |
|---|---|---|
| `service.service_type` | registrar, gateway, jobs, admin | the binary is its type |
| `b2bua.relay_provisional_responses` | B2BUAs | always relayed; `forking.deduplicate_provisionals`, `early_media_policy` |
| `b2bua.insert_record_route` | B2BUAs | a B2BUA is the UAS |
| `b2bua.forking.mode` | B2BUAs | each group's strategy |
| `b2bua.forking.propagate_cancel` | B2BUAs | always, RFC 3261 §16.7 |
| `b2bua.media_anchoring.anchor_for_{nat,recording,dtmf,transcoding}` | B2BUAs | `media_anchoring.mode`; turning these off breaks NAT, recording or DTMF |
| `b2bua.media_anchoring.rewrite_sdp_connection` | B2BUAs | anchoring always rewrites; `core.nat.rewrite_sdp` |
| `b2bua.transfer.loop_detection` | B2BUAs | `max_forwards` (§3), and D1 |
| `b2bua.transfer.send_notify_progress` | B2BUAs | RFC 3515 requires it (`Refer-Sub: false` honoured since v0.25.820, relayed since v0.25.823) |
| `b2bua.transfer.cleanup_on_failure` | B2BUAs | always |
| `core.security.max_headers` | SBC | siphon-rs refuses over 200 |
| `core.security.max_uri_length` | SBC | siphon-rs refuses over 2,048 |
| `core.security.block_suspicious_uris` | SBC | no defined pattern for SIP; scanners are blocked by the sign-in security blocks |
| `core.security.validate_source_ip` | SBC | on, it refuses every NATed phone; `received`/`rport` per RFC 3581 |
| `core.nat.force_rport` | SBC | always: responses go to the packet's source |
| `core.nat.enable_srtp` | SBC | each trunk's `srtp.mode` |
| `core.nat.stun_servers`, `core.nat.turn_servers` | SBC | `core.nat.public_ip`; STUN/TURN are the WebRTC gateway's |
| `core.admission.include_retry_after` | SBC | always sent; `retry_after_secs` |
| `core.metrics.enabled` | SBC | always collected |
| `core.rate_limit.global` | SBC | `core.admission.max_cps` |
| `core.rate_limit.per_ip.auth_attempts` | SBC | `security.max_auth_failures_per_source` (its bucket is built and never checked) |
| `core.siprec.include_metadata` | SBC | RFC 7866 recorders need it |
| `stir_shaken.signing_cert_path` | call manager | the certificate URL is what verifiers fetch |
| `redis.pool_size` | gateway, jobs | one multiplexed connection |
| `calls.enable_refer` | call manager | `[b2bua.transfer] policy = "deny"` |
| `events.redis_channel`, `events.redis_stream_key` | call manager | already refused at start |
| `media.codecs` | conference | `conference.allowed_codecs` |
| `queue.default_tenant_id` | call manager | `[service] default_tenant_id` |
| `conference.default_max_participants` | conference | each meeting's `max_participants` |
| `service.config_reload_interval_secs` | conference | the settings store |
| `flows.tts_api_key` | IVR | the TTS server's accounts |
| `voicemail.beep_audio_path` | voicemail | a generated tone |
| `service.shutdown_timeout_secs` | presence | `drain_wait_secs` |
| `api.provisioning_auth_token` | admin | the tenant's provisioning URL |
| `storage.min_connections` | admin | the pool keeps no minimum |
| `event_bus.buffer_size` | events | the bounded channel of §2.7 |
| `upstream.call_manager_url` | events | the whole `[upstream]` section |

The rows that D3, D4 and D7–D11 settle as delete join this list.

## 6. Restart and bootstrap rows

281 of the 289 rows are read and act as their class says. The other eight:

| Service | Key | Class | Finding | Change |
|---|---|---|---|---|
| admin | `storage.max_connections` | restart (pool) | never applied (§2.6) | build the pool from the delivered settings, or class it bootstrap |
| admin | `cluster.redis_url` | bootstrap | read only after the store is up | restart (store) |
| media | `media.xdp_interface`, `media.xdp_mode` | restart (device) | compiled out: forge-api's `xdp` feature is never on | D4 |
| media | `media.xdp_enabled` | restart (device) | only logs "not available" | D4 |
| media | `storage.read_replica_url` | bootstrap | a pool opened and never read from | delete |
| SBC | `cluster.enabled` | restart (store) | the reason was copied from the call manager; the SBC keeps registrations in memory | reword |
| SBC | `core.siprec.recording_dir` | restart (directory) | already re-read per call (`local_capture.rs:119`) | live |
| SBC | `core.nat.external_ip` | restart | ignored unless NAT was on at start (§2.5) | follow `nat.enabled` live |

Some keys only act in one build or mode, and the catalog should say so:
- the presence server's `redis.url` and `redis.node_id` need the non-default `redis` feature;
- `conference.video_device` needs `video-hwaccel`;
- the call manager's `sip.sips_bind` needs `tls` and a certificate;
- `service_type` on most binaries only names the node in cluster membership.

A test should hold every restart and bootstrap row to being read, as L0b's test does for live rows.

## 7. Phases

| Phase | What | Notes | Done |
|---|---|---|---|
| U1 | §2.1–2.3: transfer class check, Max-Forwards and 483, the REFER policy bug | a failing test first for each; release note for the transfer check | #594, v0.25.805 |
| U2 | registrar expiries and 423; presence per-AOR limits and `max_subscriptions`; the WebSocket size and bounded channel; shutdown timeouts; Redis timeouts and one gateway connection | small, one PR | #595, v0.25.806 |
| U3 | `media.codecs`, the maximum call duration, the SBC's per-IP metrics, §6's fixes (admin pool, NAT address, SIPREC directory, reclasses) | | #598, v0.25.809 |
| U4 | what §4 decides to implement (D1, D2 with a siphon-rs release, D5, D6) | siphon-rs v2026.12.13.2 | #599, v0.25.810 |
| U5 | delete §5 and the settled D rows: refused at start, with the upgrade note; a catalog test holding restart and bootstrap rows to being read | the refusal follows a release that warned, which v0.25.746–750 did | #600, v0.25.811 |

Beside the phases, a wideband call's recording was found playing at half speed while U2 was under test: forge-media v2026.12.13.1 resamples each leg to the file's rate, and a call with a G.722 or Opus leg is recorded at 16 kHz (#596–#597, v0.25.807–808).

As built, U5 also removed the *never read* mark from the catalog: a key no binary reads is deleted, not kept. `every_restart_and_bootstrap_setting_is_read` scans each binary's code for a field access, so a restart or bootstrap row nothing reads fails CI.

**Questions for the owner:**
- **Q1:** the D1–D11 recommendations.
- **Q2:** should the transfer class check (§2.1) default on? The recommendation is yes, with a release note.
- **Q3:** the 423 for too-short registrations replaces today's silent raise. Some old phones re-register with the minimum after a 423, as RFC 3261 says, so this should be safe. Keep the raise as an option?

## 8. What the upgrade found

The nightly's stack job starts the shipped stack on the last release, then upgrades it. The upgrade from v0.25.803 to U5 found an admin with no Redis.

**Cause.** A node imports its file into the store once (`docs/CONFIGURATION_IN_DATABASE.md` C3a). From then on, a store key its file still sets is drift: reported, but not applied. A key that was bootstrap, or marked never read, when the node imported was left out of that import. U4 made the admin's `cluster.redis_url` a store key, where it had been bootstrap, and U2–U4 began to read 38 keys that imports had skipped as never read. A node upgraded from an earlier release therefore dropped its file's value for those 39 keys, and the store held none. The admin lost its Cluster, Services and Logs pages and its shared rate limits. Other nodes fell back to the default for any of these keys their files set. Releases v0.25.810–812 have this defect.

**Fix (#602, v0.25.813).** `fcp_settings::promoted::PROMOTED` lists each key that became a store key, with its release. A delivery names the releases a node's import has taken. Until a release is taken, the node keeps its file's value for that release's keys and asks for an import. The admin then imports only those keys, by §2.7's rules: a value already in the store stands, and a different one becomes a conflict. Each release is recorded once per node (`node-promoted:<kind>:<node>:<release>`). The same fix stopped a node file that sets only `[service]` from being mistaken for an export. Upgrades go straight from v0.25.809 or earlier to v0.25.814.

**Guard (#604, v0.25.817).** `crates/fcp-settings/file_keys.txt` keeps every key ever read from a node's file. Lines are only ever added, so regenerating the file cannot hide a move. The catalog test `a_key_the_store_takes_from_a_nodes_file_is_promoted` fails on a store key found in that file unless `PROMOTED` lists it.

**The rule from here.** Moving a key from a node's file into the store is a data migration for every node already running, not a mark in the catalog. Give it a `PROMOTED` entry with the release that moves it, and prove it with an upgrade from the previous release.
