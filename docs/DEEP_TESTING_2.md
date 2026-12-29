# Deep testing, second pass

*Drafted 2026-12-19, after SNMP (v0.25.838). Agreed 2026-12-19: every question on its recommendation. Q10, which real-world accounts exist, is still open; only D8b needs it.*

The first pass (`docs/DEEP_TESTING.md`, agreed 2026-10-13) ran D0 to D8
between 2026-10-13 and 2026-11-25. Since it was written, about thirty
projects have landed. The API went from 412 operations to 719. Two
binaries (`fcp-backup`, `fcp-link`'s site work) and most of the
platform's administration (settings, keys, backups, SNMP, providers)
are new.

This pass has two parts, done together:
- **Review.** What the first pass left behind, and whether it still
  tests what it did.
- **New tests, then the whole run.** Tests for what came after,
  written into the suites the first pass made. Then D0 to D8 run again
  from the start, with each phase's checklist automated wherever a
  stand-in or a harness can do it.

## 1. What the first pass left behind

Some of the first pass's suites are generated from the code, so they
grow on their own. The others test only what someone wrote into them.

| Phase | What it left | Does it keep up? |
|---|---|---|
| D0 | A failed scheduled run opens or comments on a `nightly-failure` issue, in all four scheduled workflows | Yes. No issue is open. The images and the stack test have passed every night this week. The soak failed on 12-05 and 12-12 (log streams, fixed in v0.25.815) and passed on 12-19. |
| D1 | `scripts/check-routes-called.py`: a route no test calls fails CI | **Yes.** `routes-uncalled.txt` is still empty at 719 operations. |
| D1 | The weekly `cargo llvm-cov` report | It runs, but under-reports (§2.2). |
| D2 | 44 SIPp scenarios against the call manager and the SBC. baresip for media (codecs, DTMF, SRTP, TLS, hold, rooms) | **No.** Only what was written in October. |
| D3a | The cross-tenant probe and the role matrix over `ROUTES` | **Yes.** A route whose ids are not seeded for tenant B fails the probe. Every new route has been seeded or excused with a reason. |
| D3b | A test for each uncalled route | Kept up by D1's gate. A new route is called at least once. Nothing checks how deeply. |
| D4 | `interactions.rs`: 40 rows over the enterprise calling features | **No.** None of parking lots, device lines, dial plans by location, presence DND, record on demand, video or the transfer check is in a row. |
| D5 | Faults at the call manager, the conference node, the events server and `fcp-jobs`, replica failover. The images' upgrade leg from the previous good nightly | Partly. New failure modes were proved alone where they were built (an admin away, a KMS key unreachable, a link cut). None is proved under calls the way D5 does. |
| D6 | `fcp-soak` weekly for four hours, plus one 24-hour run | Partly. It starts 12 of the compose stack's services: not `fcp-backup`, `fcp-tts` or the registrar. Its load is calls, rooms and an API round, nothing added since October. |
| D7 | Playwright opens every page in the navigation as a super admin and an end user. CRUD for ten objects, and a spec for each page added since (parking, dial plan, backups, SNMP, providers…) | Mostly. Every page is opened. About twelve pages' forms are never filled in (§2.4). |
| D8 | Three sessions on the D8 server, 86 findings | By hand. Several of its items now have stand-ins (§2.5). |

## 2. What the review found

### 2.1 What came after the plan

What landed after 2026-10-13, and the phases each needs:

| Project | Calls (D2, D4) | Faults (D5) | Soak (D6) | UI (D7) | By hand (D8) |
|---|---|---|---|---|---|
| NAT and TLS (`NAT_AND_TLS.md`) | ✓ | | | | ✓ |
| Record on demand, contacts | ✓ | | | | |
| Presence a person sets | ✓ | | ✓ | | |
| Services and beacons | | ✓ | | | |
| Parking lots | ✓ | ✓ | | | ✓ |
| Lines on a device | ✓ | | | | ✓ |
| Call diagnostics, captures | ✓ | | | ✓ | |
| Every tenant its own system | ✓ | | | ✓ | |
| Softphone video, forwarding rooms, transport-cc | ✓ | ✓ | ✓ | | ✓ |
| Webinars, HLS, RTMP | ✓ | ✓ | ✓ | ✓ | ✓ |
| Logs in the admin | | ✓ | ✓ | | |
| Speech per tenant, caps, recognition | ✓ | ✓ | ✓ | | ✓ |
| Scheduled backups | | ✓ | ✓ | ✓ | ✓ |
| Sign-in security | ✓ | ✓ | ✓ | ✓ | ✓ |
| Storage monitoring | | | ✓ | | |
| Dial plans by location | ✓ | | | ✓ | |
| Voicemail PINs and email | ✓ | ✓ | ✓ | | ✓ |
| Cloud PSTN providers | ✓ | ✓ | | | ✓ |
| Key management | | ✓ | | | ✓ |
| Configuration in the database, live settings | ✓ | ✓ | ✓ | ✓ | |
| The settings audit (Max-Forwards, 423, the transfer check, Refer-Sub) | ✓ | | | | |
| SNMP | | ✓ | ✓ | | ✓ |

### 2.2 Coverage under-reports the binaries

The weekly report says 78.3% of lines. Its low numbers are partly real
and partly the job's environment:

- **The job installs none of CI's tools:** SIPp, baresip, restic, the
  REST server, rclone, net-snmp or Chromium. Every suite needing one
  skips there, so the code those suites reach counts as unreached.
  - `fcp-backup` reads 16%. Its whole-system restore reads 5.1%, its
    API 7.2%.
  - `fcp-call-manager` reads 58% and `fcp-conference-server` 68%.
- **Real gaps the report shows anyway:**
  - `fcp-cli` at 3.9%: the TUI's views are untested;
  - the queue's audio at 21% and its handler at 34%;
  - the presence server's XCAP at 4.6% and its HTTP API at 33%;
  - the conference server's `health.rs` at 37% of 4,380 lines.

### 2.3 Isolation outside the API

D3a probes the API, but tenant data now leaves FCP by more ways than the
API:
- tenant webhooks and `/me/events`;
- the log viewer's records;
- SNMP traps, whose filter can include sites;
- a site's records shipped up its link.

Each was tested for its own tenant where it was built. Nothing sends
tenant B an event of every type and checks that tenant A hears none.

Secrets are the same story: sealed in a dozen places, each tested where
it was written:
- settings marked secret;
- provider credentials;
- the email relay's password;
- SNMP communities and v3 keys;
- backup targets;
- identity provider secrets;
- RTMP keys.

Nothing seeds every one and reads every response for them.

### 2.4 Forms no test fills in

`pages.spec.ts` opens every page, but these pages' create and edit
forms are never used by a test:
- groups;
- classes of service;
- extensions;
- hunt and pickup groups;
- account codes;
- header rules;
- least-cost routes;
- SIPREC;
- push apps;
- capture allows;
- hoteling;
- phone templates.

The first pass's unfixed S3 also remains: the UI shows every button to
every role.

### 2.5 By hand, then and now

What D8 tested by hand, or wanted to, that a stand-in can now do:
- the providers' APIs (`fcp_testkit::pstn`);
- Cloud KMS and AWS KMS (`key_managers`);
- Yealink RPS and Poly ZTP (`redirection`);
- OIDC and SAML (`oidc`);
- APNs and FCM (`push`);
- an SNMP manager (net-snmp);
- an S3 bucket (Garage, `s3`);
- SMTP (`sinks`).

These were run by their own feature's tests, not as D8's checklist run
end to end.

What only the real thing can show:
- the Poly phone;
- Twilio's network and a real number bought through its API;
- a real push to a sleeping phone;
- Safari;
- a manager such as Zabbix or LibreNMS reading the MIB;
- a real bucket;
- mail reaching an inbox rather than spam;
- YouTube or another RTMP ingest;
- the cloud speech providers.

A real deployment also has what no stand-in has: a NAT at the provider's
edge, a public certificate, real latency.

## 3. Goals and non-goals

The first pass's goals and non-goals stand (`DEEP_TESTING.md` §3).
Added:
- **Every new suite generated where it can be,** like D1's gate and
  D3a's probes, so the next feature is tested by default and this
  review is not needed a third time.
- **D8's checklist run by a program where a stand-in exists,** and
  against the D8 server itself where only the real network will do.

## 4. How the session runs

As in the first pass (`DEEP_TESTING.md` §4):
- each phase writes its tests, then fixes what they find;
- a failing test comes first, then the fix;
- a bug too large for the phase becomes an issue labelled
  `deep-testing`;
- severities S1 to S3 are as defined there.

Findings go in §9 of this document.

## 5. Phases

The phases keep the first pass's names, each run again from its start.

**D0 again. The nightly.**
- Confirm all four scheduled workflows are green and that their failure
  reports work. Fail one on purpose on a branch.
- Give the coverage job CI's tools (Q3), so its numbers mean what they
  say.

**D1 again. Measure.**
- The route gate stands.
- Re-run coverage with the tools, then list the twenty largest files
  under 50%. Each later phase reads that list for its area.
- Decide about `fcp-cli` (Q2).

**D2 again. Clients that are not ours.** New SIPp scenarios, each
against the binary that serves it:
- **INFO packages** (`fcp-view`, `fcp-qa`, `fcp-chat`, `fcp-content`):
  - an unknown package (469);
  - a body that is not JSON, or oversized;
  - chat and hand floods;
  - INFO outside a call.
- **Subscriptions:**
  - the conference roster (RFC 4575), outside the call and with another
    call's `Target-Dialog` (403);
  - shared-line `call-info` and `line-seize`;
  - park slots as presentities;
  - message summary after a restart (the VVX's stale-nonce storm, D8
    finding 39).
- **The settings audit's protocol answers:**
  - `Max-Forwards` 0 and 1 (483);
  - a short `Expires` (423 with `Min-Expires`);
  - `Refer-Sub: false`, direct and relayed.
- **Push and location:**
  - a REGISTER with RFC 8599 parameters (555 when push is off);
  - a multipart INVITE with a PIDF-LO, well-formed and malformed.
- **Hostile traffic against sign-in security:**
  - wrong passwords to a block, the doubling and a deny rule;
  - unanswered challenges;
  - the SBC's `no_trunk`;
  - all of it with two sources sharing one address.
- **TLS and NAT:**
  - SIPp over TLS through a flow, with keepalives;
  - two clients behind one address (NAT_AND_TLS's failure, by an
    independent client).
- **BFCP:** a malformed and an out-of-order BFCP stream at
  `[conference] bfcp_bind`.

baresip:
- a video call through the anchored relay, if the runner's baresip
  carries a video source (Q4);
- a G.722 call recorded and checked at 16 kHz;
- a transcoded G.711 to Opus call whose timestamps are checked on the
  receiver's clock;
- telephone-event at another payload type than 101.

**D3 again. Every route, tenant and role, and beyond the API.** Three
new generated probes (§2.3):
- **Every event, every tenant.**
  - Raise one event of each type in `PlatformEvent::EVENT_TYPES` for
    tenant B.
  - Tenant A's webhook, `/me/events` socket, log view and a tenant-scoped
    SNMP destination hear none of them, and B's hear what B's filter
    names.
  - A new event type is covered the day it is added.
- **Every secret, every response.**
  - Seed a recognisable value into each sealed place: settings marked
    secret in the catalog, and each table with sealed columns.
  - Read every GET route as each role and every export, and fail when
    a value appears.
  - The secret list comes from the settings catalog and from the
    storage layer's sealed columns, not from a hand list.
- **Every synced route at a site.** For each resource the journal
  carries, the site's admin refuses a write (`managed_by`), generated
  from the journal's table list.

**D4 again. Feature interactions.** New rows in `interactions.rs`,
chosen pairwise as before. Each row's outcome is written from its
design document before it is run:
- parking lots by location, with transfer to a slot, a park timeout's
  fallback and a suspended parker;
- device lines (own, shared, on behalf) with DND, forwards and find-me;
- dial plans by location: site codes through forwards, transfers and
  find-me, and `served_by`;
- presence DND set by the person, against queues and hunt groups;
- record on demand through hold, transfer, park and a room;
- a video call through hold, park, transfer, find-me and a forward on
  no answer;
- the transfer class check with find-me and a forwarded referrer;
- a provider number's owned caller ID with forwards (`keep_to_owned`);
- emergency calls from a hoteling guest, from a suspended user and with
  DND on;
- a voicemail PIN lockout beside a hoteling PIN;
- a speech cap reached during a flow.

**D5 again. Faults, with calls up.** Each of these is taken away and
brought back while calls, registrations and their records flow, as the
first pass did:
- the admin, with nodes on their last-known-good settings, including a
  node restarted while it is away;
- a live setting changed mid-call: the RTP range, a TLS identity
  reloaded, a listener moved;
- the KMS key unreachable at start and mid-run, and a secret manager
  reference unreachable;
- `fcp-backup` killed mid-backup, and mid whole-system restore at each
  step: drained, database swapped, volumes restored;
- an SNMP manager unreachable, then the events server down while a
  threshold crosses;
- the email relay down while voicemail is left;
- a provider's API down or throttling (429) during a purchase and the
  order sweep;
- the TTS or recognition provider down: the default steps in;
- a webinar's stage node killed with edges up, and an HLS-writing node
  killed;
- an RTMP ingest dropped, resumed from a keyframe;
- the push provider down while an app is woken.

**Upgrade with data:**
- The images' upgrade leg now starts from the last good nightly. Add
  legs from the last release tag and from an older one (Q5): the
  v0.25.810 promoted-keys bug was only caught because a nightly was old
  enough.
- The upgrade leg runs with SNMP, backups, a provider account and a
  site configured, not an empty stack.

**D6 again. Soak.**
- Add `fcp-backup` (a backup every 15 minutes to a directory) and the
  registrar to the soak's services.
- Add loads:
  - a forwarding video room (the testkit's `VideoLeg`);
  - a webinar with an audience, chat and questions;
  - a live setting changed every few minutes;
  - an SNMP destination with a listener;
  - wrong passwords from a few sources;
  - voicemail with email to a sink;
  - presence changes.
- Judge the growth of the tables these write, each with its retention
  or a reason it grows.
- One 24-hour run on a VM, as before (Q6).

**D7 again. The UI.**
- CRUD for §2.4's twelve pages, checked through the API.
- `pages.spec.ts` as a tenant administrator too, not only the super
  admin and the end user.
- The join page in Firefox as well as Chromium, with fake media (Q7).
- The role finding: hide what the role may not do, using the permission
  table the API already enforces (Q8).

**D8 again. The real world.** Two parts:
- **D8a, automated against the D8 server.** A suite in `fcp-testkit`
  aimed at a deployed stack by its public name (Q9). It:
  - registers testkit phones over TLS from outside;
  - calls between them, to voicemail, a flow and a room;
  - checks audio both ways through the provider's NAT;
  - runs the admin's API round;
  - sends an SNMP test trap to a listener it runs.

  It runs after every D8 upgrade and leaves nothing behind. It replaces
  the hand smoke test done after each upgrade.
- **D8b, by hand.** A fourth session with what only the real thing can
  show (§2.5), for the features built since session 3:
  - video between two Anvils and with browsers;
  - screen share;
  - a webinar watched by HLS;
  - Poly with lines, shared appearances and park slots on its keys;
  - a number bought from Twilio through FCP;
  - backups to a real bucket;
  - SNMP into a real manager;
  - voicemail by email to a real inbox.

## 6. Order

1. **D0 and D1** first, in one PR: the coverage job's tools and the
   list they produce.
2. **D3's three probes:** generated, cheap, and the most likely to find
   an S1.
3. **D2.**
4. **D4.**
5. **D5,** including the upgrade legs.
6. **D6,** then its 24-hour run.
7. **D7.**
8. **D8a** whenever the D8 server is up. **D8b** when you are at hand.

Each phase is one PR, or two where it is large (D2 and D5 likely split
in two).

## 7. What this costs

- **Actions time:** the coverage job gains the CI tools (about five
  minutes).
- **The upgrade legs:** each adds about 15 minutes to the nightly.
- **The 24-hour soak:** one e2-standard-4 VM for a day.
- **D8a:** makes test calls on the D8 server after each upgrade, all
  between its own phones (no PSTN).

## 8. Questions

**Q1. Scope.** All of it, in §6's order?
*Recommendation:* yes.

**Q2. `fcp-cli`.** The TUI is at 3.9% coverage and nothing in CI
starts it. Test it, or declare it unsupported and stop shipping it?
*Recommendation:* test its API client against a live admin (the
commands), and leave the TUI views to a render test of each view with a
recorded model. A tool for operators that silently breaks is worse than
none.

**Q3. Coverage job tools.** Install SIPp, baresip, restic, the REST
server, rclone, net-snmp and Chromium in the weekly coverage job?
*Recommendation:* yes, the same steps as CI's test job, shared rather
than copied.

**Q4. baresip video.** If Ubuntu's baresip lacks a test video source,
build one into the harness, or leave video to the testkit's `VideoLeg`
and Anvil?
*Recommendation:* use baresip's `fakevideo` if the package has it,
otherwise leave video to `VideoLeg` and D8b. Not worth a baresip build.

**Q5. Upgrade legs.** From which releases?
*Recommendation:* the last release tag and the release before it, each
night. A release that no longer starts against today's schema is a
finding, not a skip.

**Q6. The 24-hour soak.** Run it again on a VM once D6 is extended?
*Recommendation:* yes, as before, removed after.

**Q7. Firefox.** Add Firefox to the Playwright run for the WebRTC join
page only?
*Recommendation:* yes. Playwright's WebKit is not Safari, so Safari stays
in D8b.

**Q8. The UI by role.** Fix the first pass's open S3 (every button for
every role) in D7, or leave it?
*Recommendation:* fix it. The API's permission table
(`route_permissions::ROUTES`) can be served to the UI, so the UI asks
the same table the API enforces.

**Q9. D8a.** Run an automated suite against the D8 server after each
upgrade, with test users of its own in a tenant of its own?
*Recommendation:* yes, in a `d8-smoke` tenant made by the suite and
left for the next run.

**Q10. Real-world accounts for D8b.** Which of these exist or can be
made:
- a Twilio number to buy (it costs money);
- a bucket (GCS through its S3-compatible API);
- an SMTP relay that is not spam-flagged;
- an RTMP ingest (YouTube Live);
- a Deepgram or OpenAI key;
- an SNMP manager on the VM?

This is for you to say.

## 9. Findings

### D0. The nightly

- All four scheduled workflows have opened and closed `nightly-failure`
  issues for real: CI #355, Images #347/#380/#433, Soak #372/#487,
  Coverage #348. The reporting works, so no run was failed on purpose.
- **The coverage job runs CI's tools now.**
  `.github/actions/test-tools` holds the tools and the test features in
  one place, used by CI's test job and the coverage job, with the admin
  UI and Chromium in the coverage job too. Each step runs under
  `bash -e` without `pipefail`, as a step with no shell did: `sipp -v`
  exits 99.

| Finding | Severity | Dealt with |
|---|---|---|
| The coverage job installed none of CI's tools and built none of its test features, so every suite needing SIPp, baresip, restic, net-snmp, the Postgres pair, the SDK toolchains or Chromium skipped there. The code those suites reach read as unreached (`fcp-backup` 16%). | S3 (a report that misleads) | Fixed in v0.25.840: the shared action. |
| A scheduled job that was cancelled, or ran out of its `timeout-minutes`, read as passing in `scheduled-run-report.sh`, which counted only `failure`. It would have closed an open issue. The soak's four hours make a timeout likely. | S3 | Fixed in v0.25.840: anything but success or skipped is a failure. |

### D1. Measure

`fcp-cli` (Q2) is tested now by `crates/fcp-cli/tests/commands.rs`:
- An admin and a call manager on a database of their own, with two
  phones registered and a call up.
- Every command runs as the built binary with `--output json`, and its
  effect is read back through the API.
- The TUI moved into the library, with a driver
  (`fcp_cli::tui::driver`). Each tab is opened by its number key and
  drawn on ratatui's test backend. A user is made through the Users form,
  and a save the API refuses must show its error.

| Finding | Severity | Dealt with |
|---|---|---|
| `fcp user create` gave every user it made the password `changeme`. Today's password policy refuses it, so the command failed. Under an older or weaker policy it made accounts with a known password. | S2 (a known password; a command that cannot work) | Fixed in v0.25.840: no password is sent, so the API makes a random one. `user password` or `user add --password` sets a known one. |
| `fcp phone update` sent the E911 street as `street`; the API's field is `address1`, so every update with an address was refused (422). No number could be given an address, and so activated, from the CLI. | S2 | Fixed in v0.25.840. |
| The phone and device write commands (`add`, `update`, `delete`, `activate`) printed a sentence whatever `--output` said, so a script could not read the id of what it made. | S3 | Fixed in v0.25.840: JSON or YAML when asked (`commands::structured`). |
| `fcp user grant` and `fcp user revoke` printed "Would grant…" and "not yet implemented", and exited 0. `fcp call originate` always failed with "not yet implemented". | S3 (commands that do nothing) | Removed in v0.25.840. |
| The binary compiled `api`, `config` and `output` a second time as its own modules, beside the library's. | — | v0.25.840: the binary uses the library's. |
| The TUI acts as a super administrator whoever signs in (`App::new`: "Temporary: Use SuperAdmin"), so it offers every action and the API refuses what the token may not do. | S3 | Left for D7's role work (Q8), which gives the UI the permission table. |
| `fcp call list` reads calls from the events server, so with none configured it lists nothing while calls are up. `call show` and `call hangup` reach the node holding the call. | — | As designed; the test takes the call's id from the node. |

Coverage with CI's tools (run 50541045360, this branch): 80.2% of
270,377 lines, from 78.3% without them. `fcp-cli` went from 3.9% to
44.7%. `fcp-backup` only went from 16% to 21.9%: its suites need what a
restore needs (Docker, the stack's volumes), which the coverage job does
not have, so D5 covers it. The twenty largest files under 50%, with
the phase that reads each:

| File | Lines | Covered | Phase |
|---|---|---|---|
| `fcp-conference-server/src/health.rs` | 4,380 | 41.4% | D3 (its routes) |
| `fcp-call-manager/src/queue_handler.rs` | 3,100 | 34.1% | D4 (queues with transfer, hold, park) |
| `fcp-cli/src/tui/views/users.rs` | 1,303 | 45.0% | D7 (forms by role) |
| `fcp-cli/src/tui/views/devices.rs` | 913 | 28.3% | D7 |
| `fcp-cli/src/tui/views/phone_numbers.rs` | 758 | 18.9% | D7 |
| `fcp-backup/src/api.rs` | 680 | 7.2% | D5 |
| `fcp-cli/src/tui/views/tenants.rs` | 659 | 30.5% | D7 |
| `fcp-cli/src/tui/views/debug.rs` | 538 | 31.0% | D7 |
| `fcp-backup/src/restore_system.rs` | 536 | 28.5% | D5 |
| `fcp-queue/src/events.rs` | 485 | 45.8% | D4 |
| `fcp-voicemail-server/src/health.rs` | 476 | 29.8% | D3 |
| `fcp-call-manager/src/queue_audio.rs` | 373 | 21.4% | D4 |
| `fcp-presence-server/src/http_api.rs` | 362 | 32.6% | D3 |
| `fcp-cli/src/tui/views/calls.rs` | 350 | 38.0% | D7 |
| `fcp-presence-server/src/xcap_server.rs` | 348 | 4.6% | D2 (XCAP from a client) |
| `fcp-cli/src/tui/views/line_bindings.rs` | 272 | 40.4% | D7 |
| `fcp-jobs/src/worker.rs` | 263 | 29.3% | D5 (a worker killed mid-job) |
| `fcp-storage-redis/src/registration.rs` | 259 | 41.7% | D5 (Redis lost) |
| `fcp-backup/src/restic.rs` | 228 | 8.3% | D5 |
| `fcp-backup/src/runner.rs` | 222 | 1.4% | D5 |

### D3. Every route, tenant and role, and beyond the API

Three generated probes in `crates/fcp-api-core/tests/api_postgres`.
Each takes its list from the code, so a new route, secret or event type
is covered the day it is added:
- **Every write a site must refuse**
  (`route_matrix.rs`, `a_site_refuses_every_write_to_what_the_cloud_syncs`).
  - Every write route in `ROUTES` is sent to a cloud and to a site
    (`managed_by`), with tenant B's seeded ids.
  - The sync journal shows which ones write a table the cloud owns.
  - The site must refuse each of those (403, "managed by the cloud").
  - 400 write routes; 86 write a synced table at the cloud; 40 tables
    reached.
- **Every secret, every response**
  (`route_matrix.rs`, `no_response_shows_a_secret`).
  - A marked value is written into every secret setting in the catalog
    and every column in `SEALED_COLUMNS`: 239 places, sealed as FCP seals
    them.
  - Every GET route, the exports among them, is read as the platform,
    as one user of each role in tenant B and as an end user: 2,192 reads
    by 9 readers.
  - A read fails if a marker appears unsealed in its answer. A read that
    gets a 5xx fails too.
  - The control: the settings export asked for secrets must show them,
    so the probe is known to see a marker when one is there.
- **Every event, every tenant**
  (`events.rs`, `no_tenant_hears_another_tenants_events`).
  - One event of each of the 200 types in `PlatformEvent::EVENT_TYPES`
    is built for tenant B from the type alone, its fields filled as serde
    asks for them.
  - Every event that carries B's id must say it is B's, and SNMP must
    read the same tenant from it.
  - Tenant A's webhook (taking every event), A's user on `/me/events` and
    an SNMP destination filtered to A hear none of them. B's webhook
    hears exactly the types its filter names.
  - 46 of the types name no tenant: the platform's own (nodes, services,
    backups, storage).
  - The log view's half was already proved by `fcp-admin/tests/logs.rs`,
    where the list and the export are held to the caller's tenant.

The binaries other than the admin take one token of their own (or
`cluster.secret`), which is a platform credential, so for them D3's
question is which routes answer without it. Their routers were read
route by route against the runbook's table. The WebRTC gateway is the
one whose callers are the public: a browser holds a token for its own
session. `fcp-webrtc-gateway/tests/calls.rs`
`a_session_token_reaches_only_its_own_session` proves that token reaches
nothing else, and that without one only `/join` and `/ready` answer.

This checks who reaches the conference, voicemail and presence servers'
routes, which D1's table handed to D3. It does not run their handlers
any further, so their line coverage will hardly move. What those
handlers do is left to D4's feature interactions and D6's soak.

| Finding | Severity | Dealt with |
|---|---|---|
| A site's admin let a tenant administrator edit and delete routing rules, which the cloud owns and the next sync overwrote. `managed::SYNCED_RESOURCES` named them `routing-rules`, and their path is `/routing/rules`. | S2 (a site's change silently lost; the two disagree until the next sync) | Fixed in v0.25.842. A unit test (`every_synced_resource_is_a_route`) fails if any entry matches no route. |
| A meeting's host, guest and panelist PINs were in every answer from `/conferences/meetings`, so any role with `conference_read`, a read-only user included, could join as a host. | S2 | Fixed in v0.25.842: the PINs are shown only with `conference_manage`, and to the meeting's owner on `/me/conferences`. |
| A PSTN account whose stored credentials could not be read answered 500 with serde's message, which quotes the text it read: the credentials. | S2 (a secret in an error) | Fixed in v0.25.842: the error names the line and column only. |
| A site user's own calling settings (`PUT /me/calling`), profile and avatar are written at the site and never reach the cloud, and the cloud's next change to that user reverts them. | S2 | #623. Fixed in v0.25.896: calling settings ship up with a `ship_seq`, and the profile with a `profile_ship_seq` and its own `profile_updated_at` (migration 206); each side keeps the newer copy, the picture stays where its file is (`fcp-link/tests/user_settings.rs`). The probe lists the three routes as the site's own. |
| `system.site_link_changed` carries the site's tenant, but `PlatformEvent::tenant_id` said it had none. So the tenant's webhooks never heard its own site go down, and an SNMP destination filtered to another tenant passed it. | S3 | Fixed in v0.25.842. |
| The runbook's route table says a binary has no routes but the ones listed, and it left out the TTS server, backup, the link and the media server. Its gateway row also missed that `/join` and `/ready` are always open and that browsers hold session tokens. | S4 | Fixed in v0.25.842. The link's `/status` is open, like jobs', on `127.0.0.1:8096`. |

### D2a. Clients that are not ours: protocol answers, location, sign-in

D2 is landing in parts rather than two:
- **D2a, this part:** the call manager and SBC against SIPp, covering the settings audit's protocol answers, push addresses, a location by value, and sign-in security.
- **D2b:** the conference server's INFO packages, roster subscriptions and BFCP.
- **D2c:** the other subscriptions, and TLS and NAT.
- **D2d:** baresip.

New scenarios in `fcp-call-manager/tests/sipp/`, from `scenarios.py` or written by hand:

| Test | What a client that is not ours sends, and what must come back |
|---|---|
| `sipp.rs` `max_forwards_is_counted_across_the_node` | `Max-Forwards: 0`: 483 before any challenge. `Max-Forwards: 1`: answered, and the callee's leg arrives with 0. |
| `fcp-sbc` `sipp.rs` `max_forwards_is_counted_across_the_sbc` | The same through the SBC from a carrier. |
| `a_brief_registration_is_told_the_minimum` | `Expires: 30`: 423 with `Min-Expires: 60`, then registered for 60. |
| `a_push_address_this_node_cannot_use_is_refused` | RFC 8599 parameters to a node without `[push]`: 555, and 400 when `pn-prid` is missing. Nothing is bound. |
| `a_transfer_without_a_subscription_sends_no_notify` | `REFER` with `Refer-Sub: false`, run by the node: the 202 says `Refer-Sub: false` and no NOTIFY follows. |
| `a_relayed_transfer_keeps_refer_sub_false` | The same with `execute = false`: the far end is asked without a subscription, and its 202 comes back saying so. |
| `emergency.rs` `a_location_written_by_another_stack_is_read_and_never_stops_the_call` | 911 from a trusted device with its own multipart body, the PIDF-LO part typed `Application/PIDF+XML; charset=UTF-8`. The device's location goes out. With a PIDF-LO that isn't XML, or a body with no closing delimiter, the call still reaches the trunk with its audio, on the site's location. |
| `a_guessing_source_is_blocked_longer_each_time_it_returns` | Wrong passwords from one address: blocked at the limit and told nothing. The next block, after it comes back, is twice as long (`repeat=1`). Others are not affected. |
| `unanswered_challenges_block_an_address_where_no_one_signs_in` | Challenges never answered: a neighbour signing in from the same address resets the count, and past the limit the address is blocked with everyone behind it (the trade-off §2.2 agreed). |
| `fcp-sbc` `sipp.rs` `a_scanner_no_trunk_names_is_blocked` | INVITEs from an address no trunk names, sent from the host's own address because a loopback source counts as the node's own: 403 thirty times, then blocked and told nothing, while the carrier's calls go on. |

The deny rule a source earns after repeated blocks is made by the admin. It is proved at the API (`api_postgres/platform.rs`). The whole path, a node's block reaching the admin and the rule coming back to every node, needs the admin, Redis and a node together, so it is left to D5.

| Finding | Severity | Dealt with |
|---|---|---|
| An SBC running on its file alone (`[core.storage] enabled = false`, the default) admitted an INVITE from any address and carried it to the core, where it was answered. The trunk-source check ran only on a node with storage. Anyone who could reach the SBC could call into the core, and out to a carrier wherever the core routes such a call onward. | S1 | Fixed in v0.25.843: the check runs on every node, taking the node's trunk set when there is no database. Every other binary passes storage, so only such an SBC changes. |
| A multipart body without its closing delimiter loses its last part: siphon-rs's parser drops it as possibly cut short, though a SIP body is complete by its `Content-Length`. A trusted phone's own 911 location is lost, and the site's goes out. The SDP comes first, so the call keeps its audio. | S3 | Fixed in v0.25.894 (siphon-rs v2026.12.28, siphon-core 0.7.10): the last part runs to the end of the body. The test now expects the phone's own location (#625). |

### D2b. The conference server: INFO, the roster, BFCP

Each test sends what a client that is not ours might, and checks what must come back:

| Test | Sent | Must come back |
|---|---|---|
| `rooms.rs` `info_a_room_does_not_take_is_refused_and_the_call_goes_on` | An INFO for a package the room never offered | 469, with `Recv-Info` listing what it takes |
| | `fcp-view` on a call that did not ask for streams | 469 |
| | A legacy INFO with no package | 200, as before |
| | `fcp-qa` and `fcp-chat` bodies that are not JSON, name no operation, or are not UTF-8 | 400 |
| | Chat one character past the limit, and a 10,000-character question | 400 |
| | Forty posts in a burst | Each taken or refused 403, never failed; the room still mixes |
| `info_outside_any_call_is_refused` | INFO in a call that has ended | 481 |
| `a_roster_naming_someone_elses_call_is_refused` | A roster SUBSCRIBE naming a participant's call, with the right tags, from another phone | 403 |
| `bfcp.rs` `a_user_is_not_taken_by_whoever_names_its_ids` | Datagrams that are not BFCP | Nothing; the floor server goes on |
| | Another address releasing, leaving or requesting with a participant's ids | Nothing believed or answered |
| | A second TCP connection naming a connected user, and a connection naming someone else | `Unauthorized Operation` |
| | A TCP frame claiming more than any message holds | The connection closes; others go on |
| | A room system reconnecting | Heard |

| Finding | Severity | Dealt with |
|---|---|---|
| An INFO with an `Info-Package` the room never offered was read for DTMF and answered 200, where RFC 6086 §4.2.2 requires 469. A client could not learn that its package was not understood. | S3 | Fixed in v0.25.843 |
| A roster SUBSCRIBE naming a participant's call in `Target-Dialog` was believed for its tags alone. A phone that saw a call's Call-ID and tags, on the path or in a log, was sent the room's roster: every participant's name and state. | S2 | Fixed in v0.25.843: the subscriber's From must also be the participant's (`user@host`). A SUBSCRIBE relayed inside the call is unchanged. |
| BFCP believed a message for the ids it names. The ids were counted from 1, so they were easy to guess. A datagram from any address took over a UDP user's address, and a TCP connection naming a user took over that user's writer. Anyone who could reach `bfcp_bind` could release or revoke a presenter's floor, request it as them, and receive the notices meant for them. | S2 | Fixed in v0.25.843: random ids, a UDP user kept to the IP address it was first heard from, a TCP connection speaking for one user and refused while another live connection holds that user. Without TLS, someone on the path can still use the ids (`VIDEO_CONFERENCING.md`'s not-done list). |
| A TCP endpoint's closed connection was never let go: the user's slot kept its sender, so the connection's writer task lived on until the slot was replaced. | S4 | Fixed in v0.25.843: freed when the connection closes, so a room system can reconnect. |

### D2c and D2d. Subscriptions, TLS and NAT; baresip (v0.25.844)

| Test | What it does | What came back |
|---|---|---|
| `mwi.rs` `a_subscription_from_another_stack_survives_a_restart` | SIPp registers, subscribes to `message-summary`, and refreshes after the node is restarted with its memory gone | Taken up: 200 with no new challenge, and a NOTIFY with the mailbox's state after the refresh |
| `calling.rs` `a_shared_line_answers_a_client_that_is_not_ours` | SIPp seizes and watches a shared line: appearance 0, 99, −1, a malformed `Call-Info`, a full line, another user's credentials, a line that is not shared, a seize left to lapse | 400 for 0 and for an index above `max_appearances`; −1 and a malformed `Call-Info` taken as "any"; 480 on a full line; 403 for another user; 404 for a line that is not shared; a lapsed seize gives the appearance back after its 15 s |
| `presence.rs` `a_parking_slot_is_watched_only_from_its_own_tenant` | Another tenant's credentials, then a wrong password, watching a slot | 401 both times, as for anyone unknown; the slot's own tenant 200 |
| `presence.rs` `a_parking_slots_lamp_lights_while_a_call_waits_in_it` | A second tenant watches its own 4320 while the first tenant's call waits in its 4320 | The second tenant's lamp stays dark |
| `srtp.rs` `keepalives_over_tls_are_answered_and_leave_the_connection_carrying_sip` | Three RFC 5626 double-CRLF pings over TLS, then an OPTIONS | Each answered with a single-CRLF pong since v0.25.897 (#627); the connection still carries SIP |
| `baresip.rs` `digits_cross_between_telephone_event_payload_types` | Our phone offers telephone-event on 96, baresip on 101; digits each way | Each side's digits arrive on the number its receiver offered |
| `a_g722_call_stays_wideband` | Two 16 kHz baresip phones on G.722, each sending a tone above 4 kHz | Each decodes at 16 kHz and hears the other's 6 or 7 kHz tone: nothing narrowband on the path |
| `a_transcoded_stream_is_timed_on_the_receivers_clock` | baresip sends Opus at 48 kHz; our phone takes PCMU and measures jitter on 8 kHz | 1.95 ms of jitter. Opus's 960 a frame let through would read as about 100 ms |
| `video_crosses_the_anchored_relay_between_phones_not_ours` | Two baresip phones with a VP8 test pattern | Each decodes the other's 320×240 picture through the relay |

Two phones behind one address are already covered: every baresip test runs both phones on 127.0.0.1.

| Finding | Severity | Dealt with |
|---|---|---|
| The node sends no RFC 5626 pong to a double-CRLF ping and closes an idle TLS connection after 1800 s, inside a 3600 s registration. Requests toward a TLS caller, and NOTIFYs, do not use the caller's flow, and TCP registrations get no flow. `NAT_AND_TLS.md` phase T1 was never done. | S2 | #627. T1a fixed in v0.25.897 (siphon-rs v2026.12.29): the pong, connections lasting the longest registration, `[sip] stream_keepalive_secs`, TCP flows and the caller's flow. T1b fixed in v0.25.898 (siphon-rs v2026.12.29.1): a subscription's NOTIFYs go down the connection its SUBSCRIBE came on, and hoteling's down the host's flow. |
| baresip drops a stream of telephone-events with no audio between them: their timestamp never moves, so its jitter buffer discards them as old and reports only the first digit's start. A phone sends audio between digits, and the test does too. Not ours. | — | Noted in the test |
| The test kit's baresip phone dropped a codec whose module could not load, and the call went out on what was left. Locally, the G.722 test had passed on PCMU because `g722.so` needed `libspandsp`. | Harness | A phone whose codec cannot load is now refused. The test kit's phone can offer telephone-event on any payload type (`Phone::set_telephone_event_pt`), and a baresip phone can run at 16 kHz and with video. |

### D4. Feature interactions (v0.25.845)

Twenty-one new rows in `interactions.rs`, each outcome written from its
design document before the row ran. The table now holds 58 rows. Its
world gains parking lots (a tenant's and a branch's), a desk phone
carrying an executive's line, two locations with site codes, and hunt
groups that ring all at once or in turn:

| Rows | What they hold |
|---|---|
| `a_parked_call_rings_its_parker_through_their_forward`, `a_parker_in_dnd_sends_the_call_to_the_lots_fallback`, `a_parker_in_dnd_with_a_mailbox_leaves_the_call_in_voicemail`, `a_suspended_parkers_call_goes_to_the_lots_fallback`, `a_branch_parkers_call_falls_back_in_the_branch_lot` | A park timeout rings the parker through their own plan, and the lot's fallback is the lot of the parker's location |
| `an_executives_dnd_keeps_their_line_quiet_on_the_assistants_desk`, `an_executives_forward_takes_their_line_off_the_assistants_desk`, `find_me_follows_an_executives_line_on_the_assistants_desk`, `an_assistant_in_dnd_still_takes_the_executives_line` | A line on another person's device follows the line's owner, not the device's |
| `find_me_reads_its_number_where_the_user_is`, `a_forward_by_site_code_reaches_the_other_location`, `another_locations_number_alone_is_not_dialable`, `an_executive_at_the_branch_rings_an_assistant_at_head_office`, `a_transfer_by_site_code_reaches_the_other_location` | Numbers are read from where the person who set them is |
| `a_hunt_group_skips_a_member_in_dnd`, `a_hunt_group_in_turn_skips_a_member_on_a_call`, `a_hunt_group_rings_a_forwarding_member_at_their_own_phone`, `a_hunt_group_in_turn_moves_on_when_a_member_does_not_answer` | DND and busy are honoured; a member's forward is not (`ENTERPRISE_CALLING.md` §3.1) |
| `a_forwarded_referrers_class_refuses_a_transfer_abroad`, `a_transfer_to_a_user_whose_forward_their_class_refuses_is_kept`, `a_referrers_class_does_not_reach_the_targets_find_me` | Each leg of a transfer is judged by the class of whoever places it |

What a row cannot say became a test of its own:

| Test | What it does | What came back |
|---|---|---|
| `emergency.rs` `a_hoteling_guest_in_dnd_reaches_911_from_where_the_phone_is` | Bob, in DND, dials 911 from a hoteling host at the branch, from his own phone, and from a desk phone of his with credentials of its own | The branch's ELIN from the host, his own from his phones, each recorded as Bob's |
| `mwi.rs` `a_locked_mailbox_and_a_locked_hoteling_login_lock_nothing_else` | Bob locks his mailbox at `*98`, then logs in at `*88`; Carol locks her `*88` login, then opens her mailbox | Each lock stays with its own PIN |
| `calling.rs` `a_partys_own_recording_survives_a_hold_and_ends_when_they_transfer_away` | Bob records the call himself, holds and resumes, then transfers Alice to Carol | Recorded through the hold; ended when Bob left |
| `a_partys_own_recording_goes_on_when_the_other_party_transfers_them` | Alice records; Bob transfers her to Carol | Alice's recording goes on and is still hers to stop |
| `a_partys_own_recording_ends_when_they_park_the_call` | Bob records, then parks Alice | Ended when Bob left |
| `video_follows_a_find_me_step` | A video call to Bob, answered by Carol's find-me step | Video both ways |
| `trunks.rs` `a_provider_connections_trunk_carries_calls_both_ways` | A stranger's call from the provider to Bob's number, forwarded back out the provider's trunk | Out under Bob's number, which the account holds, with his `Diversion` |
| `fcp-media` `a_nodes_own_provider_at_a_cap_gives_way_to_the_default`, `a_provider_the_caller_names_is_still_refused_at_its_cap` | A node whose `[tts]` names a provider, at the tenant's cap on it | Asked again without the provider, so the server's default speaks; a provider a caller named is still refused |

Already covered elsewhere: video through hold, park, transfer and a
forward on no answer (`calling.rs`), and a queue skipping an agent in
DND (`presence.rs`). Not applicable: a room records itself, so record
on demand does not reach one.

| Finding | Severity | Dealt with |
|---|---|---|
| 911 from a hoteling host or a device with credentials of its own went out with no callback number and no location. The emergency path looked the caller up by SIP name as a user, so a device's name found no one. The call reached the PSAP as `"lobby" <sip:lobby@…>`, and the record named the device. | S1 | Fixed in v0.25.845: the device's effective user (the guest, else the owner) is the caller. The host's own site places the call, because a lent host is not among the guest's devices. |
| A hunt group ringing in turn rang its first member until the node's fork timeout and never the next. A member on a call was not skipped. | S2 | Fixed in v0.25.845: each phase is rung for its own time, then the next. Members in DND, or busy under `skip_busy`, are passed over. At the end, the group's no-answer destination, else 480. |
| A recording a party started on demand went on after that party transferred themselves out or parked the call. The two left were recorded at the request of someone no longer there. Nobody on the call could stop it: the starter was no longer a party (404), and the others had not started it (409). | S2 | Fixed in v0.25.845: the recording ends when its starter is no longer on the call. The call manager's parties hook now takes several listeners. |
| A node whose `[tts]` remote names a provider was answered 429 once the tenant reached its cap on that provider. The request counted as one that named the provider, so the call's prompt was silent. `SPEECH_CAPS.md` says the default speaks. | S3 | Fixed in v0.25.845: the node's own choice is asked again without the provider. A provider the caller named is still refused. |
| A suspended user's phones are refused at sign-in, so a suspended user cannot dial 911 from them. `USERS.md` makes no emergency exception. Kari's Law asks that any phone able to call out reach 911. | — | Answered: no. A suspended user's phones hold no registration and place no call, 911 included, which Kari's Law does not ask of a phone that cannot call out. `USERS.md` now says so, and that a phone that must always reach 911 is a device owned by an active user (v0.25.860). |
| A call transferred into a recorded call (Carol, above, joining Alice's recording) hears no announcement: consent plays once, when recording starts. The same holds for record-all and API recordings. | S2 | Fixed in v0.25.860: a leg taken by another party while the call is up (`CallManager::set_on_leg_replaced`) hears the announcement, or one beep where the tenant only beeps. `calling.rs` `a_party_transferred_into_a_recorded_call_hears_the_announcement`. |

### D5a. Faults with calls up (v0.25.846)

Each fault was taken away and brought back while a call was up, with
tones played both ways to show that media still flowed, not just that
the dialog lasted. Where a fault had been proved alone before, it is now
proved under a call:

| Test | Fault | What came back |
|---|---|---|
| `settings.rs` `calls_ride_out_the_admin_going_away_and_a_restart_without_it` | The admin killed with a call up; the call manager restarted while it is away; the admin back | The call carries on and a new call is placed. Restarted, the node runs on its last-known-good settings and carries calls. Once the admin is back, the beacon's source is `admin` again and a live `registrar.realm` change applies with a call up. |
| `a_new_rtp_range_is_taken_by_the_next_call` | The RTP range moved and `http.bind_address` moved with a call up | The call stays up both ways, the next call takes the new range, and `/calls` on the new port lists the call. |
| `the_call_managers_tls_identity_reloads` | The TLS identity renewed and the listener moved with a TLS call up | The call stays up, and its BYE goes over the connection made before the renewal. |
| `trunks.rs` `calls_go_out_a_sealed_trunk_while_kms_is_away` | Cloud KMS unavailable mid-run, then the node restarted while it is still away | Calls go out authenticated with the sealed trunk password the node already opened. Restarted, the node waits, starts once KMS is back, and a phone registers and calls out. |
| `push.rs` `a_push_service_outage_leaves_desk_phones_ringing_and_apps_unreachable` | APNs answering 503 | A desk phone still rings. An app alone gets 480 within 10 s and keeps its push address. Once APNs is back, the app is woken and answers. |
| `fcp-tts-server` `fallback.rs` (two tests) | A tenant's TTS provider and its recognizer down when asked | The server's default speaks and hears. A request that names the provider is told it failed. |
| `fcp-events-server` `snmp.rs` `a_threshold_crossed_while_the_events_server_is_down_is_trapped_when_it_returns` | The events server stopped while the admin raises `system.process_resource_high` | The event waits on the stream. Once the server is back, the manager gets `fcpProcessResourceHigh` once. |
| `api_postgres` `pstn.rs` `a_purchase_and_its_order_ride_out_the_provider_failing` | Telnyx down (503) during a purchase; throttled (429) on the retry and during the order sweep | The failed purchase is kept with the provider's reason, and buying again retries it in place. Throttling is waited out. A sweep that cannot read the order leaves it on order, and the next sweep settles it. |
| `fcp-notify` `voicemail_email.rs` `a_relay_back_between_tries_delivers_and_only_then_deletes` | The email relay down while voicemail is left, for a mailbox that deletes what it emails | The message is kept while the email waits. Once the relay is back, the next try delivers it, and only then is the message deleted. |

Already covered elsewhere: Postgres and Redis away, a killed node and
failover (`faults.rs`); the events server down or killed
(`fcp-events-server` `faults.rs`); a killed CDR processor (`fcp-jobs`);
the relay down until `email.failed` (`voicemail_email.rs`); an SNMP
manager that stops answering informs (`snmp.rs`); a secret manager
unavailable at start, waited out or given up on
(`fcp-storage-postgres` `secret_references.rs`). References are read
once at start, so a manager lost mid-run changes nothing.

| Finding | Severity | Dealt with |
|---|---|---|
| A tenant's speech provider that failed when asked to speak (its service down, its key refused) answered 500, so every prompt of that tenant's calls was silent. The default stepped in only when the provider's service could not be built, or at a cap. D5 expected the default to step in, as it does at a cap (`SPEECH_CAPS.md`). | S2 | Fixed in v0.25.846: a provider the request did not name is followed by the default when it fails. |
| The same for recognition. A tenant's recognizer that failed when asked to hear answered 502, so a Gather by speech went deaf. `TENANT_RECOGNITION.md` says the default hears when the tenant's recognizer cannot, a refused key included. | S2 | Fixed in v0.25.846 for `/v1/transcribe`. A stream already running stays with its recognizer. |
| A purchase that failed because the provider was down was kept as failed, and buying the same number again was refused 409 "is in FCP already" until someone dismissed the failed row. | S3 | Fixed in v0.25.846: the tenant's own failed purchase on the same account is retried in place. |

### D5b. Killed mid-way: backups, restores, the stage, the stream (v0.25.847)

Each service was killed outright (`SIGKILL`, as a container stopped
hard is), at a point where it had work under way. Then it was started
again, to see what it found and what it left:

| Test | Killed | What came back |
|---|---|---|
| `fcp-backup` `backup.rs` `a_backup_killed_midway_is_marked_failed_and_the_next_succeeds` | `fcp-backup`, and restic with it, while restic read the files | The run cut short is failed with `system.backup_failed`. The next backup succeeds, retention's prune included, over the lock and the packs the dead one left. |
| `a_restore_killed_at_each_step_is_put_right_when_the_service_returns` | `fcp-backup` during a whole-system restore, once in each of three steps: stopping the services, restoring the database, restoring the files | Each time, the services are started again and the database takes connections. Before the swap, the restored copy is dropped and the job says nothing was changed. After it, the job says the files may be partly restored, to restore again, and where the old database is. |
| `fcp-conference-server` `cluster.rs` `a_webinar_s_stage_killed_moves_the_stage_and_the_audience_hears_on` | A three-node webinar's stage, live, with an attendee on each edge | The call manager moves the host off the dead node. Once the host gives the PIN again, their node claims the stage, the webinar is still live, and both edges' attendees hear the host. |
| `rooms.rs` `a_stream_cut_short_by_its_node_dying_ends_and_replays` | The node writing a webinar's HLS stream, mid-stream | Started again, it closes off the stream's row, ends its playlist, and serves the replay as one MP4. |

Already covered elsewhere: an RTMP ingest dropped and the push resumed
from a keyframe (`rooms.rs` `a_live_webinar_is_pushed_over_rtmp_until_it_ends`).
The upgrade legs from release tags are D5c.

| Finding | Severity | Dealt with |
|---|---|---|
| A whole-system restore cut short left the services stopped, with nothing to start them again: the deployment stayed down until someone found out why. `restore.json` said "running" for ever. A kill during the database step also left the half-made copy behind. | S1 | Fixed in v0.25.847. The job records what it stops before it stops it, and the names of the databases it makes. `fcp-backup` puts a cut-short restore right when it starts, as above. |
| The swap renamed the live database aside, then the restored one in, as two statements. A restore cut short between them would leave no database under the name every service connects to, and the old one closed to connections. | S1 | Fixed in v0.25.847: both renames are one transaction. At start, `fcp-backup` opens both names to connections again. |
| A backup cut short stayed `running` for ever on the Backups page. | S3 | Fixed in v0.25.847: at start, `fcp-backup` fails its runs still marked `running` and announces each with `system.backup_failed`. |
| A stream cut short by its node dying was closed off in the database at restart, but its playlist never got `EXT-X-ENDLIST`. A player on the replay link treated it as live and waited for a live edge that would never come. | S3 | Fixed in v0.25.847: closing off a stream's row ends its playlist. |
| A webinar host moved off a dead stage is asked for the PIN again, as any caller moved off a dead node is (`DEEP_TESTING.md` D5b). Until they give it, nobody holds the stage and the audience hears silence. | S2 | Fixed in v0.25.860: each conference node keeps a migration ticket in Redis for every caller it holds through a call manager, and the call manager moves a caller off a dead node with it, so they come back as who they were with no PIN. `cluster.rs` `a_webinar_s_stage_killed_moves_the_stage_and_the_audience_hears_on` no longer dials the PIN. |
### D5c. Upgrades from releases (v0.25.848)

The images workflow's `upgrade` job runs two legs each night, as Q5
agreed: from the last release tag, and from the one before it. Each leg
starts the stack on that release's images and compose project. It then
uses the stack: the `fresh` call, then `populate`, which configures what
the release has of the following, each with a secret it seals:

- an SNMP destination with a community (releases from v0.25.828);
- a backup destination, with a backup run to it;
- a provider account, checked against a stand-in Telnyx.

Then the leg upgrades the stack in place to the night's images and runs
`upgraded` and `populated`. After the upgrade:

- a test trap reaches a manager under the community sealed before;
- the backup's point is listed and another backup runs;
- the account checks against the provider with its sealed key.

A release that no longer starts or upgrades fails its leg, as Q5 asks.
The nightly's own leg, from the last good nightly, is unchanged.

Each leg also sets up a site on the release (v0.25.861): the release's
site project and images, enrolled to the release's cloud, checked by
`compose_site.rs` as the `stack` job checks it. The site is backed up
with the cloud, then upgraded after it, as `SITE_SETUP.md` §7 says, and
`a_site_set_up_before_the_upgrade_carries_on` checks the following:

- its link comes back on the certificate it enrolled with, and its call
  manager is on this release;
- the user made before the upgrade still registers;
- an extension and a user made in the cloud afterwards reach the site;
- a call between them at the site is heard, and its record is shipped
  up to the cloud;
- the site's admin still refuses what the cloud owns, and the site is
  in step.

### D6a. The soak's new loads (v0.25.849)

D6 is split three ways. D6a covers the services and the loads that need
no media of their own. D6b adds the video forwarding room and the
webinar. D6c is the 24-hour run on a VM (Q6).

What D6a adds to the soak:

- **Services:** the registrar and `fcp-backup` now run in the soak
  (`ComposeStack::start_local_services`; `fcp-backup` only where restic
  is).
- **Loads** (`fcp_loadgen::soak::extras`, and `fcp-soak --extras`
  against the compose stack):
  - a live setting (`snmp_agent.contact`) changed every five minutes;
  - an SNMP destination sent every call and registration event, with a
    manager listening;
  - wrong passwords from 127.0.0.2–4;
  - three phones kept on the registrar;
  - a message every three minutes, for a mailbox that mails it to a sink
    and deletes it once sent;
  - a backup every fifteen minutes, and one at the start;
  - each person's presence set and set back in every API round.

  Each load counts in the soak's API outcomes: a 5xx or no answer fails
  the run. The report gives what reached each sink, and the first errors.
  The 90-second run in CI checks that each load did its work.
- **Table growth:** every table the new loads write is judged. A table
  that grows by design is named with its reason.

Findings:

- **S2, fixed: every forward to voicemail was refused once a deployment
  had a second tenant.** The call manager forwards to the voicemail
  server by address (`127.0.0.1:5072` in the compose and single-node
  files). The handler leaves loopback and private addresses out of tenant
  derivation, and its default-tenant fallback gives nothing once there
  are two tenants. So the voicemail server answered 403 "no tenant
  context", and every caller to an absent user heard a failure.
  - A forward to the voicemail server now names the call's tenant, caller
    and id, as a call into a conference room does
    (`create_outbound_call_for`).
  - The voicemail server believes those headers from a new
    `[sip] trusted_edges`: live, loopback by default, so a call manager
    on the same host works without a change.
  - Test: `fcp-voicemail-server/tests/messages.rs`
    `a_forward_names_its_tenant_where_there_are_two`.
- **S3, fixed: `presence_history` was never deleted.** It gets a row per
  presence change, from every call and every status a person sets. The
  soak's own list of allowed growth said it was swept by retention, but
  no retention setting or sweep reached it.
  - The presence server now deletes changes older than
    `[presence] history_days` once an hour: 30 days by default, and 0
    keeps them.
  - Test: `fcp-storage-postgres/tests/integration.rs`
    `presence_history_is_pruned_before_a_cutoff`.
- **Kept, with a question: `backup_runs` and `settings_history` are never
  deleted.** Both grow slowly in use: a few backup runs a day, and a row
  per setting an administrator changes. Both are history someone reads.
  The soak lists them as growing by design.
- **Seen, to judge in D6c:** in the 90-second run, Postgres connections
  rose from 85 to 92 and the admin's resident memory climbed. The run is
  too short to tell a pool filling from a leak.

Owner question (D6a): should backup runs and the settings history be
kept for ever, or swept after a time? *Answered:* backup runs are swept
after a year, keeping each destination's last good run of each kind
(`fcp-backup`, hourly, v0.25.860; `fcp-storage-postgres/tests/backup_runs.rs`).
The settings history is kept, as the audit log is.

### D6b. A video room and a webinar in the soak (v0.25.854)

The soak keeps two more rooms busy (`fcp_loadgen::soak::stage`, and
`fcp-soak --extras`), through the call manager as a phone joins them.

- **A video room that forwards** (`video_mode = auto`, VP8):
  - Its people (`vid1…`) join with `Recv-Info: fcp-view`, send fifteen
    frames a second, stay, leave and join again, staggered so the room
    is never empty and never all new.
  - A stay forwarded no video while others were in the room is an error.
  - A conference server built without native codecs (the local soak's)
    is seeded to offer the raw test codec, as the conference tests are.
- **A webinar:**
  - The host joins by PIN, takes it live by `*95` and stays on the stage
    for the whole run, playing a tone every two seconds.
  - Attendees (`wbatt1…`) come in with `#`, must hear the tone, then ask
    a question (`fcp-qa`) and post to chat (`fcp-chat`), stay, and leave.
  - Each is counted with the API's outcomes, so a refusal fails the run.
- **Growth:** chat messages and questions are named as growth kept under
  the tenant's retention policy.

The 90-second run passes: 16 video stays with 11,999 packets forwarded,
and 24 webinar visits. Every visit heard the stage, asked a question and
posted to chat. It found no new faults.

`snmp_deliveries` passes 1,000 rows in a short run. It is capped at
1,000 per destination, by a sweep on a timer, so it levels just above
that. It stays judged, so the 24-hour run (D6c) shows whether the cap
holds.

### D6c. Twenty-four hours on a VM (v0.25.878)

The soak ran three times for 24 hours on an e2-standard-4 VM in GCP (Q6),
against the nightly images and the compose stack with the registrar's
profile. It ran with `fcp-soak --extras`: every load from D6a and D6b, a
30-minute warm-up, and a sample every 30 seconds. Each VM was deleted
once its report was copied. The weekly soak (`soak.yml`) now runs the
extras and the registrar too.

| Run | Images | Calls answered | Room joins answered | API failures | Backups failed | Webinar visits that heard the stage | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 2699a80c (v0.25.856) | 43,197 of 43,201 | 14,360 of 14,367 | 2 | 8 of 98 | 291 of 8,778 | failed |
| 2 | 98d39e4b (v0.25.864) | 43,197 of 43,201 | 14,366 of 14,366 | 1 | 0 of 98 | 9,493 of 9,493 | failed |
| 3 | 8638a693 (v0.25.872) | 43,201 of 43,201 | 14,375 of 14,375 | 0 | 0 of 97 | 9,496 of 9,497 | passed |

Findings, by run:

- **S1, fixed (#643): the conference server cut every long call at its
  session timer.** It answered every caller `Require: timer;
  refresher=uac`, even a phone that never said it supports session
  timers, and then hung up on any call nobody refreshed.
  - So the webinar's host was cut 45 minutes in, and the audience heard
    a silent stage for the other 23 hours (run 1: 291 of 8,778 visits
    heard it).
  - The answer now follows RFC 4028 §9: the caller refreshes when it
    supports the timer, else the room does, by re-INVITE at half the
    interval. A call ends only when a refresh is refused or unanswered.
- **S2, fixed (#643): backups failed when a file went away mid-backup.**
  restic exited 3 when a CDR spool segment was removed between its
  listing and its read. A vanished file is now let go; any other unread
  file still fails the backup.
- **S2, fixed (#643): Postgres refused 3,903 connections.** Every pool
  may hold 50, and the compose Postgres kept its default of 100. Both
  compose projects now set `max_connections=400`, and a backup's dump
  waits for a free connection.
- **S1, fixed (siphon-rs v2026.12.23, #644, #646): about one call in ten
  thousand rang and never connected.**
  - The callee answered, but the node never got the 200. It arrived
    during a burst of chat and question INFOs, and the SIP socket's
    receive buffer overflowed: run 2 counted about 163,000 UDP receive
    buffer errors.
  - siphon-rs never sent a 2xx again (RFC 3261 §13.3.1.4), so one lost
    packet lost the call.
  - Now an INVITE server transaction stays Accepted after its 2xx
    (RFC 6026) and repeats it until the ACK. The SIP socket asks for a
    4 MiB buffer, and every host FCP sets up raises `net.core.rmem_max`
    (D8, CI's jobs, the soak VM, the guides).
- **S2, explained and fixed (siphon-rs v2026.12.23): six silent legs in
  runs 1 and 2.** They were the callees of the lost answers. The old
  stack closed the INVITE transaction at the 2xx, so the caller's
  retransmitted INVITE rang the phone a second time, giving a leg nobody
  sent audio to. The old builds of runs 1 and 2 still had this bug; run 3
  had none. Test: a retransmitted INVITE rings once and gets the same
  200 (`fcp-testkit` `phone.rs`).
- **S2, fixed (siphon-rs v2026.12.24, #645, #647): a 2xx never
  acknowledged left a call up for good.**
  - RFC 3261 says the dialog should then be ended with a BYE. The call
    manager now hangs the call up after 64·T1 with Reason 408
    (`AnswerNotAcknowledged`).
  - The conference server, which answers in its own handler, lets the
    participant go. These were the seven room joins lost in run 1.
- **S3, fixed here: the soak never judged what its sinks received.** In
  all three runs the voicemail caller hung up three seconds after the
  answer.
  - On the stack the greeting is spoken in full by the TTS server, so
    every caller left during the greeting. No message was recorded (470
    of 470: "Failed to start beep tone", logged after the BYE), and none
    was mailed. All three reports said `messages 470 emails 0`, and
    nothing failed.
  - The caller now speaks for twelve seconds from the answer, past the
    greeting and the beep.
  - `ExtrasReport::shortfalls` fails the run when a message was not
    mailed, a backup failed, or a webinar visit never heard the stage.
- **Seen, not yet judged: a caller to a mailbox with no greeting may
  never hear the beep.** With no greeting and no TTS, as in CI's local
  stack, the voicemail server plays the beep in the first 400 ms after
  the answer. The test phone never heard it, whether or not it sent
  audio from the answer: 65 packets reached it in 45 s. To check by hand
  in D8b, with a mailbox whose greeting is silence.
- **Kept: the one unheard visit in run 3.** It was reported 82 seconds
  after the run's 24 hours were up, as the host left. The VM's driver predated D6b's fix
  that leaves out a visit cut by the stop. A driver built from this
  release leaves it out.
- **Owner question: questions refused at the cap.** A sitting takes
  2,000 questions (`MAX_QUESTIONS_PER_ROOM`). A day-long sitting reached
  the cap after about nine hours, and each question after that was
  refused 403 (about 7,700 in run 3). The cap is by design. But the `fcp-qa`
  INFO maps "too many" to 403, the same answer as "not allowed".
  *Recommendation:* answer 486 (busy here) with the reason in the body,
  so an app can tell the room is full from being refused.
  *Answered (v0.25.879):* 486 Busy Here with "too many questions" in a
  text/plain body, relayed to the phone by the call manager; the
  gateway's question route answers 429.

D6a and D6b left three things to judge over a day. All three held in
run 3:

- **Postgres connections:** level at 93–94 in every quarter of the day.
  The rise seen in the 90-second run was the pools filling.
- **The admin's resident memory:** 316 MB, 320 MB, 286 MB and 286 MB by
  quarter.
- **`snmp_deliveries`:** level at 1,065–1,082 rows. The cap of 1,000 per
  destination holds.

No service grew in memory, descriptors, threads or sockets. What did grow
is named in `EXPECTED_GROWTH`: the log streams in Redis (trimmed at
100,000 lines or 24 hours, so past the soak's end), and table rows kept
by retention.

### D7a. The UI by role (v0.25.855)

D7 is split three ways:
- **D7a:** the UI by role (Q8), with the pages opened as a tenant
  administrator and a read-only person.
- **D7b:** the forms of §2.4's twelve pages, each checked through the
  API.
- **D7c:** the WebRTC join page in Firefox (Q7), and the TUI by role.

What D7a adds:

- **`GET /api/v1/auth/access`** lists every route the caller may call,
  as `METHOD template`. It answers from the same table `enforce` applies
  (`route_permissions::allowed_routes`, through the new `allows`).
  `route_matrix.rs` checks it for every role in all three deployment
  modes: it lists exactly what the table gives each role, and the
  matrix already proves the API answers by the table.
- **The admin UI asks it** at each new access token
  (`stores/access.ts`).
  - The navigation shows only pages whose read route the person may
    call.
  - A page opened by address that the person may not read says so,
    instead of a page of refused requests.
  - The admin UI's write buttons and menu items are drawn only for
    those who may call their write: `Button`'s `requires` (248 of
    them) and `useCan()` (391 route strings in all). A script checks
    every string against the table.
- **Playwright** (`pages.spec.ts`) now also opens every page as a
  tenant administrator and as a read-only person:
  - No page may ask for something its role is refused.
  - A read-only person may see no button that writes.

The second role's runs found pages asking for what the role may not
read:

| Finding | Severity | Dealt with |
|---|---|---|
| Every button showed to every role (the first pass's open S3). | S3 | Fixed: as above. |
| In an enterprise, a tenant administrator's Routing page asked for `GET /trunks`, which the role is refused there by design, and failed with a 403. | S3 | Fixed: asked only of someone who may read trunks. |
| A read-only person's Devices page asked for `GET /provisioning/key`, the tenant's provisioning secret, and failed with a 403. | S3 | Fixed: the provisioning URL card is shown only to someone who may read the key. |
| Buttons that only edit a draft (Speech's language rows, Emergency's contacts) showed to people who could not save. | S4 | Gated on the save's route. |

### D7b. The forms no test filled in (v0.25.856)

Three new Playwright specs fill in the forms of §2.4's twelve pages:
`crud-calling.spec.ts`, `crud-operations.spec.ts` and
`crud-platform.spec.ts`. Each object is made, changed and deleted through
its page, and each step is checked through the API:

| Page | What the test does |
|---|---|
| Groups | Made, given a role, its description cleared, deleted. |
| Classes of service | Made, international allowed, the call limit cleared, caller ID withheld, video off, deleted. |
| Extensions | Made for a user, moved to a service, deleted. |
| Hunt groups | Made, given members, a strategy, a ring time, a no-answer destination and skip-busy, deleted. |
| Pickup groups | Made, renamed, a member dropped, deleted. |
| Account codes | The policy turned on and off; an authorization code (its digits never returned) and a matter code made, changed and deleted. |
| Least-cost routes | Made on a trunk, its cost changed and turned off, deleted. |
| Hoteling | A device made a host and back. A session seeded as `*88` would leave it, ended by an administrator and kept as "Ended by an admin". |
| Capture allows | An app and its owner allowed, both allows ended. |
| Phone templates | Made, tried with sample values, changed, deleted; one made from a starter and deleted. |
| Header rules | Made, turned into a modify rule and off, deleted. |
| SIPREC | A recording server and a rule, each made, changed and deleted. |
| Push apps | An APNs app with a key made at run time: made, given a second topic and the sandbox, deleted. The key is never in any answer. |

Found on the way:

| Finding | Severity | Dealt with |
|---|---|---|
| Deleting a class of service took one click, with no confirmation. | S3 | Fixed: confirmed first, as every other page does. |
| Icon-only buttons had no accessible name: Groups' and Classes of Service's edit and delete, a group member's remove, the flow builder's clear and remove, a registration's remove, a greeting's delete, a toast's dismiss and the token dialog's show and copy. A screen reader read them as "button". | S4 | Fixed: each has a name. |

CI found the load's own mistakes, not the server's:
- The first attendee could arrive before `*95` had taken the webinar
  live. The host now waits until the room tells it, by `fcp-qa`, that
  the webinar is live.
- A visit could start just as the run ended. The host had left, so the
  sitting had ended, and the visit waited in a new sitting's lobby with
  nothing to hear. Such a visit is now not counted.
- A visit that misses the stage now says whether it heard it late or
  never, and how many packets arrived.
- `FCP_SOAK_ATTENDEES` makes the webinar busier: 12 attendees for five
  minutes made 228 visits, and every one heard the stage.

### Beside D6b. A NAT rebinding left the phone deaf (v0.25.853)

This was found while chasing D6b's silent attendee, which turned out to
be the load's own fault. Reading forge-engine's latch showed what it does
with a phone whose packets start coming from another port on the same
IP, as they do when a NAT rebinds. It took those packets and forwarded
them, but kept sending to the old port. A rebinding NAT has dropped that
port, so the phone heard nothing for the rest of the call.

`calls.rs`'s `a_phone_whose_nat_rebinds_mid_call_is_heard_and_hears`
proves it. Two phones behind NAT are in a call. Alice's media moves to a
new port mid-call (the test kit's new `MediaLeg::rebind`), with nothing
said in SIP. Before the fix, Bob heard Alice, and Alice received 0
packets at her new port.

| Finding | Severity | Dealt with |
|---|---|---|
| A phone whose NAT rebinds mid-call hears nothing from then on: the node takes its packets from the new port and sends to the old one. | S2 | Fixed in forge-engine 0.8.3. |

How the fix behaves:
- A leg that learned its address from a packet follows its peer to the
  new port once five packets in a row come from it. That is 100 ms, so
  one straggler from the old port starts the count again.
- `forge_rtp_latch_moved_total` counts each move.
- A leg whose address its SDP named is not moved. Some equipment sends
  from one port and listens on another.

### D7c. The join page in Firefox, and the TUI by role (v0.25.857)

**The join page in Firefox (Q7).** `rooms.rs`'s
`the_join_page_works_in_firefox` drives the page in Playwright's Firefox
with its fake camera and microphone, in a VP8 room with a phone. All of it
worked:
- The room bound Firefox's three simulcast layers (640×480, 320×240,
  160×120) and decoded the largest.
- The phone heard Firefox's 1 kHz microphone.
- Firefox decoded the room's picture and received its sound.

The room is VP8 only, because Playwright's Firefox has no OpenH264.

The first run showed Firefox receiving no audio. Nothing was wrong:
an idle test phone sends nothing, and a room where no one else sends
audio sends the browser none. The phone now speaks.

The finding was that **the gateway's browser tests had never run in CI.**
They run only where `FCP_TEST_PLAYWRIGHT` names a Playwright package, and
no job set it. The test tools now install Playwright's Chromium and
Firefox for every test job, set it, and build the conference server with
`video-vpx`. The three Chromium tests (simulcast, the forwarding grid,
transport-cc) pass locally before their first CI run.

**The TUI by role (Q8).** The TUI acted as a super administrator whoever
signed in. Now:
- It asks `GET /auth/access` at start, as the admin UI does since D7a.
- It offers a tab only if the token may call the list behind it.
- It offers an action key only if the token may call the action's route.
- If it cannot ask, only the dashboard is offered and the reason is shown.

`commands.rs`'s `the_tui_offers_each_role_only_what_it_may_do` signs in
as the static token, a tenant administrator, a read-only user and an end
user. For each, it compares the tabs offered with the lists the API
lets that token read: they agree. A read-only user pressing `a` in Users
is refused before any form is shown.

| Finding | Severity | Dealt with |
|---|---|---|
| The WebRTC gateway's three browser tests never ran in CI: nothing set `FCP_TEST_PLAYWRIGHT`. | S3 (tests that only ran by hand) | Chromium and Firefox installed for every test job; `video-vpx` in the test features. |
| The TUI offered every tab and action to every role (first pass, D1). | S3 | Fixed: tabs and keys from `/auth/access`. |
| The TUI's tenant keys (`a`, `e`, `d`) checked no permission at all. | S3 | Fixed with the rest. |
| In Line Bindings, `d` deleted the selected binding at once, with no confirmation and no permission check. | S3 | Fixed: checked, and `d` must be pressed twice. |
| The TUI's header named a user and role it made up ("admin", super administrator). | — | It says what the token is: platform administrator, administrator or user. |

### D8a. The D8 server from outside (v0.25.858)

`crates/fcp-testkit/tests/d8.rs` checks the D8 server the way a
customer's phones and an operator reach it: by its public name, through
this machine's NAT and Google's. `deploy/gcp-d8/smoke.sh <domain>` runs
it. The script reads the admin's static token from the VM over IAP SSH
into its own environment and never prints it. The test skips unless
`FCP_D8_DOMAIN` and `FCP_D8_TOKEN` are set.

What one run does:
- **A tenant of its own.** `d8-smoke` claims `smoke.<domain>`. It holds
  three users (2901, 2902, and 2903 with a mailbox), a flow on a number
  that plays an uploaded 1,200 Hz prompt, and room 2990. The first run
  makes them and later runs reuse them. Each run sets new random
  passwords, so none is kept anywhere.
- **Two phones over TLS.** The test kit's new `Phone::outside` binds
  every address, names its LAN address as a phone behind a router does,
  and checks the certificate against the server's name under the public
  roots.
- **A call between them**, with a tone each way.
- **The flow**, heard playing its prompt.
- **Voicemail.** The call to 2903 leaves a message. The test finds it
  through the API and deletes it.
- **The room**, with both phones talking at once.
- **The admin's API.** It reads twelve tenant lists, the services, the
  cluster and the SNMP catalog. It checks both phones are among the
  registrations and that the calls left records.
- **An SNMP test trap.** A v2c destination points at a listener the test
  starts on the VM over IAP SSH. The listener must receive a trap
  carrying the destination's community, and the destination is deleted
  after.
- **Nothing left behind.** The phones unregister at the end.

Every failure is collected, so one run reports all of them.

The first runs against D8 (v0.25.838) passed everything except audio.
Registration over TLS, the flow (once the phone sent RTP, as every
phone does), the API round and the SNMP trap all worked. These findings
came out of it:

| Finding | Severity | Dealt with |
|---|---|---|
| The test kit's TLS phone checked the certificate against the host each request named. A phone in a tenant's own domain (`smoke.d8.feryx.io`) at a server whose certificate is `d8.feryx.io` could not connect. | Test kit | Fixed: `Phone::set_tls_server_name`. |
| A TLS phone behind NAT without RFC 5626 outbound had no audio either way when called. The registrar keeps such a phone's Contact as sent, a LAN address, and reaches it down its connection. The callee's leg was judged by that Contact, so it never learned the phone's address: the node sent the audio to the LAN address and refused what came from the router ("Rejected RTP packet … leg b (not its peer)"). A desk phone on TLS behind a router is the common case. Anvil uses outbound, so the hand sessions never hit it. | S2 | Fixed: the callee answering down a connection is judged by where the connection comes from. `srtp.rs` `tls_phones_behind_nat_hear_each_other` failed both ways before the fix. |
| A phone behind NAT that dialled a room through the call manager heard nothing. The call manager drops its media from every room call so that the conference server meets the phone directly, but the phone's SDP names a LAN address the conference server cannot reach. | S2 | Fixed: a caller behind NAT keeps its media at the node, which learns where it is. A PIN entered by RFC 2833 still reaches the room. `rooms.rs` `a_phone_behind_nat_is_heard_in_a_room_and_hears_it` failed (0 packets to Alice) before the fix. |
| The two fixes above broke Anvil's CI against the compose stack from 2026-12-23 (v0.25.901 fixed it): five tests (rooms, their video, a TLS callee's sound) heard and saw nothing. Anvil beside the host-networked call manager names its loopback address in its SDP, while its connection leaves by the machine's LAN address, so it was judged behind NAT and its packets from loopback were refused ("disallowed by latch policy"). | S3 | Fixed: a client naming loopback and seen at one of the node's own addresses is on the node's machine, and its SDP is believed (`nat::learns_media_address`). `rooms.rs` `a_phone_behind_nat_sees_a_video_room_and_is_seen` proves a phone really behind NAT still gets a room's video and is seen. |
| Voicemail refused every call in a tenant other than the default ("no tenant context could be derived from SIP addressing"). | S2 | Already fixed on main by D6, which names the caller's tenant on a forward to the voicemail server. D8 ran v0.25.838, from before it. |

The suite is green against D8 only after D8 is upgraded to a release
with these fixes. Until then it reports the two audio findings and the
voicemail refusal.
