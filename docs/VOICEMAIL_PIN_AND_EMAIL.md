# Voicemail PINs and email (D8 findings 83, 83a, 84)

Designed 2026-12-01. Two gaps found on D8 that share one page of settings and
one sender:

- **A voicemail PIN can be guessed forever.** A caller gets three tries per call
  and is hung up on, then calls again. Nothing counts across calls, nothing
  locks, nobody can see or lift a lock, and the only rule on a PIN is "4 to 8
  digits", so `1234` and `0000` are accepted.
- **Voicemail never reaches anyone's inbox.** A mailbox stores
  `email_notification`, `email_address`, `attach_audio` and
  `include_transcription`, and the API and the user's page let them be set, but
  nothing reads them. The one SMTP relay FCP has is `[notifications.smtp]` in
  the events server's TOML file, used only for emergency notices.

## 1. What there is

**PIN checks.** One path, whatever the entry point:

- `VoicemailService::verify_pin` (`crates/fcp-voicemail/src/lib.rs`) finds the
  mailbox by id or extension and answers it or nothing (missing, disabled,
  wrong PIN alike).
- The flow node `VoicemailAccess { max_pin_attempts (3), on_auth_failure }`
  (`fcp-flow/src/schema.rs`) is run by `handle_voicemail_access`
  (`fcp-sip/src/flow_handler.rs`): digits to `#`, 10 s, a wrong PIN plays
  `vm_incorrect_pin`, the last plays `vm_auth_failed` and takes
  `on_auth_failure` (hang up).
- `*98` (`fcp-sip/src/handler.rs`) and the standalone voicemail server
  (`build_voicemail_access_flow`) both build that flow inline. So does any
  tenant flow with the node.
- The count is a local of the loop: nothing persists.

**PINs as kept.** `VoicemailMailbox.pin` is a bcrypt hash
(`hashed_pin` → `storage::password::hash_pin` → `validate_pin`: digits only,
4–8, constants). A user's own `User.pin` (hoteling's `*88`) is hashed the same
way. Set by `POST`/`PUT /voicemail/mailboxes`, `PUT /me/voicemail`, and the
user routes; none check strength.

**Email.** `fcp-notify`'s `EmailChannel` (lettre 0.11, `SmtpSettings`) is
built by the events server from `[notifications.smtp]`, a sealed password
opened through the database, for `EmergencyNotice` only. `voicemail.received`
and `voicemail.transcribed` go out on the event bus (WebSocket, webhooks) and
nowhere else. Users have `email`.

**Settings.** Platform settings live either in `config_settings` (keyed by
service, section, tenant; the System Settings JSON editor) or a single-row
table (`sign_in_security`). Tenants keep their own policies as JSON on the
tenant (`sign_in`, `offboarding`, `calling`, `diagnostics`).

## 2. The model

### 2.1 A PIN policy per tenant

A tenant's `voicemail_pin` policy, as JSON on the tenant like `sign_in`, with
the platform's default where a tenant has none (Q1):

| Field | Default | Range | |
|---|---|---|---|
| `max_failed_attempts` | 6 | 3–50 | wrong PINs across calls that lock the mailbox |
| `lockout_secs` | 1800 | 0, or 60–604800 | 0: locked until someone unlocks it |
| `min_length` | 4 | 4–12 | |
| `max_length` | 10 | `min_length`–16 | (today 8; raised so a long PIN can be chosen) |
| `reject_trivial` | true | | refuse runs and repeats (§2.2) |
| `reject_extension` | true | | refuse the mailbox's extension, or its reverse |
| `attempts_per_call` | 3 | 1–10 | as today, now a setting |

`validate_pin(pin, &policy, extension)` replaces the constants and answers
which rule failed, so a person is told why ("a PIN cannot be 1234").

### 2.2 Trivial PINs

Refused when `reject_trivial`: one digit repeated (`0000`, `111111`); a run
up or down by one (`1234`, `98765`, wrapping `8901`); a repeated pair or
triple (`1212`, `123123`); and a short list of the most guessed PINs
(`2580`, `1004`, `6969`, birth years 1950–2010 as four digits — Q4). The list
is in the code, not a setting.

### 2.3 Lockout across calls

- `voicemail_mailboxes` gains `failed_pin_attempts`, `pin_locked_until`,
  `pin_locked_at` (migration).
- `verify_pin` answers `Verified`, `Wrong { remaining }` or `Locked { until }`.
  A wrong PIN adds one; `max_failed_attempts` locks the mailbox for
  `lockout_secs` (or until unlocked). A right PIN sets the count to zero.
  Counted in one statement (`UPDATE … SET failed_pin_attempts =
  failed_pin_attempts + 1 … RETURNING`), so two nodes counting the same
  mailbox agree.
- **A locked mailbox** plays `vm_locked` ("This mailbox is locked. Contact your
  administrator.") and takes `on_auth_failure`, without asking for digits.
  Saying so is the norm for voicemail (Q3); the caller learns only that this
  mailbox is locked, which the owner needs to hear.
- **What lifts a lock:** time (`lockout_secs`), an administrator's Unlock, a
  new PIN set by an administrator or by the owner signed in to their page.
  Each starts the count again.
- **Seen and kept:** `voicemail.pin_locked` and `voicemail.pin_unlocked`
  events; the lockout in the sign-in security history (§2.4 of
  `SIGN_IN_SECURITY.md`) as a fourth kind, `voicemail_pin`, with the calling
  numbers in place of addresses; the mailbox list's Locked badge and Unlock; the
  user's own page saying the mailbox is locked and that setting a new PIN unlocks
  it.

### 2.4 PINs that already exist

The policy applies when a PIN is set. Existing PINs are hashes and cannot be
judged, so they keep working (Q5). A PIN typed in at the phone is judged when
it is checked: a right PIN that breaks the policy is accepted, and then the
caller is asked to choose a new one before reaching their messages (the
`*98` menu's "change PIN", made the first step), once per mailbox until they
do. The same holds for a PIN set before a tenant tightened its policy.

### 2.5 An email relay the admin keeps

- **The platform's relay** in a single-row `email_relay` table: host, port,
  security (`none`, `starttls`, `tls`), username, password (sealed with
  `fcp-crypto`, never returned), from address, from name, reply-to. Set on
  **System › Email** with **Send a test email**.
- **A tenant's own relay** (Q2): the same fields on the tenant, used for that
  tenant's mail when set, else the platform's. A tenant administrator sets it
  on their Settings.
- **Who sends:** the events server, as today, now reading the relays from the
  database (the file's `[notifications.smtp]` still works where there is no
  row, so nothing changes on upgrade). It reads the relay at each message, so a
  relay saved in the admin is used from the next message on without a restart
  (no `system.config_changed` is needed).
- Emergency notices use the same relay.

### 2.6 Voicemail by email

- **When:** a message is left in a mailbox with `email_notification`.
- **To:** the mailbox's `email_address`, else its owner's `email`.
- **What:** subject "New voicemail from <caller name> <number>" (Q6); text
  and HTML bodies with the caller, time, length, mailbox and a link to the
  user's voicemail page; the transcription when `include_transcription` and
  one is made; the audio as an attachment when `attach_audio` (WAV as kept, or
  MP3 if the media stack can make one — Q7). Branded with the tenant's app name
  and logo.
- **The transcription wait:** the events server hears
  `voicemail.message_recorded` and queues the email as a row. With
  `include_transcription` and `transcription_enabled` on the mailbox and no
  transcription on the message yet, the row is due 60 s on
  (`[voicemail_email] transcription_wait_secs`); `voicemail.transcribed` makes
  it due at once. Past the wait it is sent saying the transcription was not
  ready.
- **The audio:** fetched from the admin by the message's id at
  `/internal/voicemail/messages/{id}/audio`, a route outside `/api/v1` that
  answers only the token the admin holds for the events server (`[events]
  auth_token`, 404 where it holds none), and reaches a message at a site
  through its link. `[voicemail_email] admin_url` names the admin; unset, the
  path the message names is read, which needs the voicemail volume mounted.
  Audio over 15 MB, or audio that cannot be fetched, is left off and the
  email says so: the person is told either way.
- **Kept:** each email in `email_deliveries` (to, subject, kind, tenant,
  status, attempts, error, sent at), retried three times over ten minutes,
  `email.failed` on the last. Swept with the CDR retention. The System › Email
  page lists recent deliveries and failures; a tenant sees its own.
- **Who sends:** the row is queued once per message (an event handed over
  again queues nothing) and claimed by one events server at a time
  (`FOR UPDATE SKIP LOCKED`, held five minutes), so the wait and the retries
  outlive a restart and two servers never send the same email. The email is
  built from the message as it is when it goes: a message deleted first is
  marked failed with that reason and not retried.
- **Delete after emailing** (Q8): a mailbox's `delete_after_email`, for people
  who want voicemail only in their inbox.

### 2.7 Sites

The PIN policy and the relays are journaled and synced to sites like the
tenant's other policies (the relay password re-sealed with the site's key,
as identity providers' secrets are). A site's events server sends its own
voicemail email through the relay it was given. (As built, E3: a site runs no
events server, so its link sends it — see the E3 note below.) Lockouts are counted where the
call lands, and shipped up with the site's other lockouts.

### 2.8 Hoteling PINs

A user's own PIN (`User.pin`, typed at `*88` on a hoteling host with their
extension) is the same guessing problem (Q9), so it is under the same
policy, read from the tenant (else the platform):

- **Set:** `POST`/`PUT /users` check it against the policy, the user's
  extension refused as a mailbox's is.
- **Counted:** a wrong PIN for an extension that names a user is counted in
  `user_pin_locks` (migration 178) as a mailbox's is, under a row lock, the
  host phone kept as where it came from; `attempts_per_call` bounds the
  tries in one `*88` call. At `max_failed_attempts` the login is locked:
  the caller hears `hoteling_locked` and the call ends, and no PIN logs the
  user in until the lock runs out or is lifted. `hoteling.pin_locked` and
  `hoteling.pin_unlocked`.
- **Lifted:** `POST /users/{username}/pin/unlock`, or a new PIN set for
  the user. The users list shows a locked PIN, with Unlock Hoteling PIN.
- **Not done:** a weak hoteling PIN is not changed at the phone; `*88` has
  no menu to change it in.

## 3. The API

| Route | |
|---|---|
| `GET`, `PUT /voicemail/pin-policy` | the tenant's policy (`voicemail_manage`) |
| `GET`, `PUT /system/voicemail/pin-policy` | the platform's default (platform) |
| `POST /voicemail/mailboxes/{id}/unlock` | lift a lock (`voicemail_manage`) |
| `GET /voicemail/mailboxes?locked=true` | mailboxes locked now, with `pin_locked_until` and the count |
| `POST /voicemail/pin-check` | "would this PIN do?", for the forms, answering the rule broken |
| `POST /users/{username}/pin/unlock` | lift a user's hoteling PIN lock (`user_update`, §2.8) |
| `GET /system/sign-in-security/lockouts?kind=voicemail_pin\|hoteling_pin` | PIN lockouts in the history, with the web's |
| `GET`, `PUT /system/email/relay`; `POST …/test` | the platform's relay (platform) |
| `GET`, `PUT`, `DELETE /email/relay`; `POST …/test` | a tenant's own relay |
| `GET /system/email/deliveries`, `GET /email/deliveries` | deliveries, paged and exportable |

## 4. Phases

- **V1 — Lockout and policy.** Migration; `validate_pin` with a policy;
  `verify_pin`'s three answers and the count in one statement; `vm_locked`;
  `attempts_per_call` from the policy; unlock; events; the policy routes; the
  forms saying why a PIN is refused; the Voicemail page's Locked badge and
  Unlock; the user's page. Proved through `*98` and the voicemail server with
  the test phone.
- **V2 — PINs that already exist, history, sites.** The change-PIN-first step
  (§2.4); `voicemail_pin` in the lockout history; the policy synced to sites
  and their lockouts shipped up.
- **E1 — The relay.** `email_relay` and the tenant's relay; System › Email
  and the tenant's settings with a test email; the events server reading them
  live, the file kept as the fallback; emergency notices through it.
- **E2 — Voicemail by email.** The email, the transcription wait, the audio,
  `email_deliveries` with retries and `email.failed`, the deliveries list,
  `delete_after_email`. Proved with `fcp-testkit`'s SMTP sink.
- **E3 — Sites.** The relays synced; a site's voicemail email sent at the site.

V1 and E1 do not depend on each other.

**Done.** V1 (v0.25.711): `fcp_core::voicemail_pin` (the policy, `check`, trivial
PINs, `PinLock`), the tenant's `voicemail_pin` and `platform_policies`, the lock
in `voicemail_pin_locks` counted under a row lock (migration 175),
`VoicemailService::verify_pin` answering `PinCheck`, the access loop taking its
tries from the policy and playing `vm_locked`, `voicemail.pin_locked` and
`voicemail.pin_unlocked`, the routes of §3 for the policy, unlock and pin-check,
every PIN set through the policy with a new PIN lifting a lock, the Voicemail
page's Locked badge, Unlock and PIN policy cards, and the user's page saying
the mailbox is locked; proved by `a_mailbox_locks_after_wrong_pins_and_is_unlocked`
and, over SIP, `wrong_pins_at_the_phone_lock_the_mailbox`. E1 (v0.25.714):
`fcp_core::email_relay` (`EmailRelay`, `RelaySecurity`, `EmailRelayStore` with
`email_relay_for`: the tenant's own, else the platform's), `email_relays`
(migration 176, the password sealed and re-encrypted with the other secrets),
`fcp_notify::relay` (`Outgoing`, `send`, `Relays` read at each message with the
file's `[notifications.smtp]` as the fallback) under the emergency notifier's
email channel, the routes of §3 for both relays and their test emails (a
password absent keeps the kept one, empty clears it; the test may try the form
unsaved), and System › Email (`EmailPage.tsx`: the platform's relay for a
platform administrator, the tenant's own for its administrators); proved by
`email_relays_are_kept_and_tried`, `a_notice_goes_through_the_tenants_relay_else_the_platforms`
and `e2e/email.spec.ts`. E2 (v0.25.715): `fcp_core::email_delivery`
(`EmailDelivery`, `DeliveryKind` `voicemail`/`test`, `DeliveryStatus`
`pending`/`retrying`/`sent`/`failed`, `RETRY_DELAYS` of 1, 3 and 6 minutes,
`EmailDeliveryStore`), `email_deliveries` and the mailbox's
`delete_after_email` (migration 177; a retention run's
`email_deliveries_deleted`), `fcp_notify::voicemail::VoicemailMailer` run by
the events server under `[voicemail_email]` (queued from the stream consumer
beside the webhooks, an event it cannot queue handed over again; the due rows
sent every `interval_secs`; the platform's own rows forgotten after 90 days),
mail with attachments (`relay::Attachment`), the subject of Q6, text and HTML
with the caller, the time in the tenant's `calling.timezone`, the length, the
mailbox, the transcription, the audio as WAV, a link to `/user/voicemail` and
the brand's logo under `public_url`, from the brand's app name; a mailbox's
address checked when set and cleared by an empty one; `email.failed`
(`SystemEvent::EmailFailed`, delivered to the tenant's webhooks);
`voicemail.message_deleted` when a mailbox deletes what it emailed (both put on
the Redis stream when the server has one, so the call managers put the lamp
out and the webhooks hear them); test emails
kept as deliveries of kind `test`; the routes of §3 for deliveries with
`status`, `kind`, `tenant` (platform) and exports; System › Email's Sent mail
and the setting on both voicemail pages; proved by
`fcp-notify/tests/voicemail_email.rs` (the email and its audio once, the wait
for the transcription, four attempts and `email.failed`, delete after
emailing), `voicemail_email_settings_and_deliveries` and `e2e/email.spec.ts`.
Not yet: delivery rows in a subject's export and erasure (they hold the
address, and go with the CDRs); MP3 (Q7). V2 (v0.25.716): a PIN that breaks the policy
opens the mailbox once more and is then changed at the phone before the
messages (`vm_pin_change_required`, typed twice, a refused one told why
by `PinRule::prompt`, the call ended if none is kept), and `*98`'s mailbox
options gain 5, change your PIN (`VoicemailService::check_new_pin` and
`change_pin`); a lock kept in the sign-in lockout history as
`voicemail_pin` (the extension as the name, the last ten calling numbers,
from `voicemail_pin_locks.callers`) or `hoteling_pin`, written in the
transaction that locks, lifted by the unlock or new PIN that clears it
(`subject_ref`), `locked_until` empty for a lock until unlocked and
`running` on the view (migration 178); hoteling PINs under the policy and
lockout (§2.8); at sites, the platform's default policy on the heartbeat's
answer (`voicemail_pin_policy`) and the tenant's with the tenant,
`voicemail/pin-policy` and `system/voicemail/pin-policy` refused at a
site's admin, unlocks the site's own, and the site's lockouts (every kind)
shipped up by `ship_seq` and kept at the cloud once under the site's id
(`site_id`, `site_lockout_id`), again when lifted; proved by
`pin_lockouts_are_kept_with_the_sign_in_history`,
`a_weak_pin_is_changed_at_the_phone_before_the_messages`,
`wrong_hoteling_pins_lock_the_login` and
`the_pin_policy_goes_down_and_pin_lockouts_come_up`. Not yet: a cloud
administrator cannot unlock a mailbox locked at a site (the lock is the
site's; its admin does).

## 5. Questions

1. **Where the policy lives.** Recommended: per tenant, with a platform
   default. Alternative: platform only.
2. **A tenant's own relay.** Recommended: yes, optional, falling back to the
   platform's. A tenant with its own domain wants mail from it.
3. **Telling a caller the mailbox is locked.** Recommended: yes (§2.3).
   Alternative: keep asking for a PIN and never accept one, which hides the
   lock from a guesser but also from the owner.
4. **Trivial PINs.** Recommended: repeats, runs, repeated groups and a short
   built-in list including four-digit years. Alternative: repeats and runs only.
5. **Existing weak PINs.** Recommended: kept, and changed at the owner's next
   dial-in (§2.4). Alternative: cleared, forcing an administrator to set new
   ones.
6. **Subject line.** Recommended: "New voicemail from <name> <number>".
7. **Audio format.** Recommended: WAV as kept now; MP3 later if the media
   stack gains an encoder.
8. **Delete after emailing.** Recommended: yes, a mailbox setting, off by
   default.
9. **Hoteling PINs (`User.pin`).** Recommended: the same policy and lockout,
   in V2 (the same guessing problem at `*88`).
