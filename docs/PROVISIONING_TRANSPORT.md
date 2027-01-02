# The transport a phone is told

Status: designed 2027-01-02, agreed 2027-01-02 on every recommendation. It follows `docs/PHONE_MODELS.md`
question 8 and takes over phase T2c of `docs/NAT_AND_TLS.md` (templates with
TLS, SRTP, keepalive and the CA), which was planned and never done.

## 1. What happened

The VVX 250 on D8 registers over UDP while Anvil on the same tenant registers
over TLS. Nothing is broken: that is what FCP tells each of them.

- `[api.provisioning] sip_transport` is one platform setting. D8 leaves it
  unset.
- Unset, a phone app's `/me/softphone` says `tls` when a call manager or
  registrar presents a certificate (`fcp_api_core::sip_edge`, T2a).
- Unset, a template is given `udp` (`ApiProvisioningConfig::transport`).
  T2a left it that way "until T2c can give a desk phone the CA".
- Set, it applies to every phone of every tenant, apps and desk phones
  alike. An operator with one tenant of modern Yealinks and another of
  SPA504Gs has to choose UDP for both or break one.

`docs/NAT_AND_TLS.md` §6 ruled out "a per-device or per-tenant transport" for
that project. The catalog now records what model a phone is, so FCP can know
which phones can do TLS. This design makes the transport a tenant's choice,
limited by what the model can do, and finishes the templates so that a desk
phone told TLS actually gets it.

## 2. What exists

- **The platform's settings.** `ApiProvisioningConfig` (`fcp-core/src/config.rs`)
  holds `sip_server`, `sip_port`, `sip_transport`, `ca_file`, `ntp_server` and
  `public_url`, all platform-scoped and live. `port_for(t)` is `sip_port`
  when set, whatever `t` is, else 5061 for TLS and 5060 otherwise. **An
  explicit `sip_port` is therefore wrong for one of two transports**: no
  deployment can mix them today without relying on the defaults.
- **Desk phones.** `provisioning::template_context` fills
  `sip_server`/`sip_port`/`sip_transport` from the platform config alone.
  The six starters map `sip_transport` to each vendor's transport key.
  Only Yealink's sets SRTP over TLS. None installs a CA, sets a TLS
  keepalive or names the TLS port apart from the UDP one.
- **Apps.** `softphone::get_config` asks `SipEdge::transport`. The answer is
  the configured transport, else `tls` when a registrar here presents a
  `sip` certificate on its beacon, else `udp`. Over TLS it adds the
  `ca_file` PEM as `ca_pem`.
- **The tenant.** `Tenant.provisioning` (`TenantProvisioning`:
  `require_device_credentials`, `networks`) is stored as `provisioning_json`,
  edited through `PUT /tenants/{id}` under `tenant_update`, journaled and
  synced to sites.
- **The model.** `PhoneModel` has `line_keys`, `blf`, `video` and
  `sidecar`, and nothing about security. Platform models are journaled to
  every site (M4).
- **The server side.** TLS flows last (T1a/T1b). SDES keys are offered only
  down TLS, and keys offered over UDP are answered in the clear (T2b). D8's
  SIP listeners carry a Let's Encrypt certificate
  (`deploy/gcp-d8/install-certs.sh`). The compose and site stacks have
  their own CA (`ca.crt`).
- **What is not recorded.** The transport a device actually registered over.
  It survives only in the binding's Contact (`;transport=`) and in whether
  its flow token is a TLS one (`fcp_sip::flow::is_tls_flow`). The admin
  cannot tell "told TLS, still on UDP" apart from "told UDP".

## 3. The model

### 3.1 The transport is chosen per tenant

`TenantProvisioning` gains a `transport` block:

```json
"transport": {
  "phones": "auto",
  "apps": "auto",
  "fallback": "udp",
  "require_tls": false
}
```

- **`phones`** is for desk phones, **`apps`** is for FCP's own app (Anvil, a
  device with `push_provider` or an app session). Each is `auto`, `udp`,
  `tcp` or `tls`. They are apart because an app is always able to do TLS
  and is handed the CA, while a fleet of desk phones may not be.
- **`auto`** means "the platform's". That is `[api.provisioning]
  sip_transport` when set; unset, TLS when a registrar here presents a
  certificate and the phone can take it (§3.3), else `fallback`.
- **`fallback`** is what a phone gets when the choice is TLS and its model
  cannot do TLS, or cannot trust the server's certificate: `udp` or
  `tcp`.
- **`require_tls`** refuses a phone of this tenant that registers or calls
  over anything but TLS (§3.6). It is off by default.

The platform's own `sip_transport` keeps its meaning for every tenant that
says `auto`. Nothing changes for a tenant that never touches the block,
except what §7 says about the upgrade.

### 3.2 A device can differ

`Device` gains `sip_transport: Option<Transport>`: unset follows its tenant,
set is that device's own. It is for the one phone that differs, and for a
pilot: moving three phones to TLS before the tenant.

### 3.3 The model says what it can do

`PhoneModel` gains `tls`:

| `tls` | Meaning | Told TLS when |
|---|---|---|
| `unknown` | Nobody has said. The default for a tenant's own model. | The tenant or device chose `tls` explicitly; never by `auto` |
| `public` | Does TLS and trusts the public roots FCP's certificate chains to (ISRG Root X1 for Let's Encrypt) | always |
| `installable` | Does TLS, but only trusts a CA its configuration installs | its template installs the CA (§3.5) |
| `none` | Cannot do TLS, or not usefully (no SRTP, broken certificate checks) | never: `fallback` instead, even when chosen explicitly |

The platform catalog's seeded models are set from the vendors' documentation
in phase P1, and D8's VVX 250 settles the open question of VVX trust of
ISRG Root X1 (`NAT_AND_TLS.md` Q6). A model's `tls` is a platform
administrator's for platform models, and a tenant's for its own and its
overrides, like every other field (`PHONE_MODELS.md` §4).

A device with no model gets `unknown`. A device whose model is `none`
and whose tenant chose `tls` is told `fallback`. The device page says why
(§5).

### 3.4 One resolution, for templates and apps

`fcp_api_core::sip_edge` becomes the one place that answers "what is this
device told", for `/provision/…` and `/me/softphone` alike:

1. **Wanted.** The device's `sip_transport`, else its tenant's `phones` or
   `apps`, else the platform's `sip_transport`, else `auto`.
2. **`auto`.** TLS when a registrar here presents a certificate *and* the
   device can take it (an app always can; a desk phone when its model is
   `public`, or `installable` with a CA to install), else `fallback`.
3. **Limited by the model.** Wanted TLS, but the model is `none`, or
   `installable` with no CA configured: `fallback`.
4. **The port** for the transport (§3.5).

The answer carries its reason (`device`, `tenant`, `platform`, `auto`,
`model_cannot`, `no_ca`), so the device page, the render preview and the
tests can all say why.

### 3.5 Ports, templates and the CA

- **Ports.** `[api.provisioning]` gains `sip_tls_port` (unset: 5061).
  `sip_port` becomes the UDP and TCP port (unset: 5060). `port_for("tls")`
  reads the new key. The upgrade moves an explicit `sip_port` to
  `sip_tls_port` where `sip_transport = "tls"` (§7).
- **Templates** are given `sip_transport` and `sip_port` as resolved, plus:
  - `srtp`: `true` over TLS. SDES is never keyed over UDP (T2b), so a phone
    told UDP is told no SRTP.
  - `sip_keepalive_secs`: the interval a phone should keep its TLS or TCP
    connection open with, derived from `[sip] stream_keepalive_secs` and
    the registrar's `max_expires`. It is 0 on UDP.
  - `ca_url`: `…/provision/<key>/ca.pem` when the device is told TLS and a
    CA is configured. The PEM is served under the tenant's provisioning
    URL, under the same key, networks and device-credential rules as every
    other file. `ca_pem` carries it inline for vendors that take it inline.
- **The six starters** set each of those with their vendor's keys: the
  transport, the TLS port, SRTP, the keepalive, and installing the CA as a
  trusted certificate. Each vendor's keys are taken from its
  administrator's guide and written into the starter with a comment that
  names the guide's section. The starters are platform templates (M2), so
  a tenant that uses them picks the change up. A tenant's own copy does
  not: §7.

### 3.6 Seeing it, and requiring it

- **Recorded.** `fcp_sip::device_sync` writes the transport a device
  registered over (`udp`, `tcp`, `tls`, `ws`, `wss`) on the device as
  `registered_transport`, beside `last_registration`. It reads it from the
  connection the REGISTER came on, not from the Contact, since a phone
  behind an ALG can say one thing and do another.
- **Mismatch.** A device told TLS that registers over something else, past
  one registration after its last fetch, is a mismatch. It is shown on the
  device and counted, and `device.transport_mismatch` is published once per
  change.
- **Required.** With `require_tls`, the registrar answers a phone of the
  tenant registering over UDP or TCP with `403 TLS required`, and the call
  manager answers an INVITE from one the same way. Trunks, sites, trusted
  edges and the node's own legs are not phones (T2b's rule) and are not
  affected. The apps and the templates are told TLS whatever was chosen
  for a tenant that requires it. A model that is `none` cannot register at
  all, and the Tenants page says how many devices that would be before the
  switch is saved.

### 3.7 Sites

Nothing new has to travel. The tenant row, the device and the catalog are
already synced to sites (the journal and M4). A site's admin resolves with
its own `[api.provisioning]`: its own listeners' certificate, its own CA
(the site seed's `ca.crt`) and its own ports. So one tenant choice means
"TLS to whichever registrar serves this phone". The site's registrar records
`registered_transport` and enforces `require_tls`, since it reads the same
tenant row.

## 4. Who may do what

| Act | Who |
|---|---|
| The platform's transport, ports and CA (`[api.provisioning]`) | platform administrators, System › Configuration |
| A tenant's `transport` block | `tenant_update` (a tenant administrator for their own) |
| A device's `sip_transport` | `device_update` |
| A platform model's `tls` | platform administrators |
| A tenant model's `tls` | `device_update`, as the rest of a tenant's models |

## 5. The UI

- **Tenants › Provisioning card.** Desk phones, apps and fallback, each
  showing what `auto` means right now ("TLS: a registrar presents a
  certificate"), plus Require TLS with its count of devices that would be
  refused.
- **Phone models.** A TLS column and field, with the four values explained.
- **Devices.** A "Registered over" column and a mismatch badge. The device
  page shows what it is told and why, with "Use the tenant's" to clear an
  override.
- **Phone templates › Preview.** Shows the resolved transport and its
  reason for the device being previewed.
- **After a change.** "Resync N phones" offers the existing resync
  (`/devices/{id}/resync`) for the devices whose answer changed.

## 6. What this does not do

- It does not make a phone trust a certificate its firmware cannot check. A
  model marked `installable` still depends on its template installing the
  CA, and one marked `none` stays on `fallback`.
- It does not choose the transport by location or network. A tenant that
  needs two transports uses device overrides.
- It does not automatically fall back a phone that was told TLS and can no
  longer register. Such a phone may not fetch again until someone reboots
  it. The mismatch is shown, and Q6 asks whether more is wanted.
- It does not change trunks, whose transport is their own (`Trunk.transport`).

## 7. Moving existing data

- **Tenants** get `transport = {phones: auto, apps: auto, fallback: udp,
  require_tls: false}` (the JSON default; no rewrite).
- **The platform default for desk phones changes.** Today unset means UDP
  for templates. Under §3.4 it means TLS for models that are `public`, or
  `installable` with a CA. To keep an upgrade from moving anybody's desk
  phones, the migration writes `phones: udp` into every existing tenant
  when `[api.provisioning] sip_transport` is unset. New tenants get `auto`
  (Q3).
- **Ports.** When `sip_transport = "tls"` and `sip_port` is set, the import
  copies `sip_port` to `sip_tls_port` and removes `sip_port`, so the meaning
  is kept. Otherwise `sip_port` stays and means UDP/TCP, as it did.
- **A tenant's own copy of a starter** keeps its body. The Phone templates
  page marks copies made before P2 as "made before TLS support", with a
  diff against the platform starter.
- **Devices** get `sip_transport = null` and `registered_transport = null`
  until their next registration.

## 8. Phases

1. **P1: the choice (fcp).** `TenantProvisioning.transport`,
   `Device.sip_transport`, `PhoneModel.tls` (migration: columns, the seeded
   models' values, existing tenants' `phones: udp`), `sip_tls_port`, the
   one resolution in `sip_edge` used by provisioning and `/me/softphone`,
   its reason on `/devices/{id}/render` and `/config-templates/preview`, the
   API's fields, both SDKs. Tests: the resolution table, a tenant on TLS
   and another on UDP rendered side by side, an app and a desk phone of one
   tenant, a site's admin resolving with its own CA.
2. **P2: templates that do TLS (fcp).** This is T2c: `srtp`,
   `sip_keepalive_secs`, `ca_url`/`ca_pem`, `…/provision/<key>/ca.pem`, and
   the six starters with their vendors' keys. Tests: each starter rendered
   for TLS and UDP and checked for its vendor's keys, the CA served under
   the key's rules, and a templated phone in `fcp-admin/tests/provisioning.rs`
   registering over TLS with the CA it was given.
3. **P3: seeing it (fcp).** `registered_transport` from the REGISTER's
   connection, the mismatch, `device.transport_mismatch`, and
   `fcp_devices_by_transport` on `/metrics`. Tests: a phone told TLS that
   registers over UDP, then over TLS.
4. **P4: requiring it (fcp).** `require_tls` at the registrar and the call
   manager (403 for phones only), at sites too. Tests: refused over UDP,
   taken over TLS, a trunk unaffected, a site's registrar refusing the
   same phone.
5. **P5: the UI (fcp).** §5, with `e2e/provisioning-transport.spec.ts`.
6. **Then: D8 by hand.** The VVX 250 told TLS with and without the CA, the
   tenant on `require_tls`, the `#627` checklist's desk-phone rows.

## 9. Questions

1. **Per tenant, with a device override?** Recommended: yes, both. Per
   location was considered and left out (§6), since a device override
   covers the exceptions without another layer.
2. **Apps and desk phones apart?** Recommended: yes. An app can always do
   TLS and is handed the CA, while a desk phone fleet often cannot. One
   setting would force a tenant's apps down to its oldest phone.
3. **The upgrade.** Recommended: existing tenants are written `phones: udp`
   when the platform setting is unset, so no desk phone changes transport
   on upgrade, and new tenants get `auto`. The alternative, `auto` for
   everyone, would move every `public` model to TLS at its next fetch
   without anybody choosing it.
4. **Does the model limit an explicit choice?** Recommended: yes for
   `none` (it gets `fallback`, and the device page says so), no for
   `unknown` (an explicit choice is believed, since the administrator
   knows their phone better than an empty catalog row).
5. **Ports.** Recommended: `sip_tls_port` beside `sip_port`, with the
   import keeping an existing TLS-only `sip_port`'s meaning. The
   alternative, a port per tenant, was left out: the listeners are the
   platform's.
6. **Falling back a phone that fails TLS.** Recommended: not automatically.
   Show the mismatch, publish `device.transport_mismatch` and offer resync.
   A fallback served at the next fetch would mostly never be fetched,
   because a phone that lost registration tends not to re-provision until
   it reboots, and it would quietly undo a `require_tls` policy.
7. **`require_tls` in this project?** Recommended: yes, opt-in per tenant
   (P4). It is the point of a tenant choosing TLS, and T2b already
   separates phones from trunks and edges.
8. **Serving the CA.** Recommended: under the tenant's provisioning URL and
   key, with its rules, and only when `ca_file` is set. D8's Let's Encrypt
   chain needs none for `public` models.
9. **The seeded models' `tls`.** Recommended: set from each vendor's
   documentation in P1, where it says which roots the firmware trusts and
   how a CA is installed. A model whose documentation does not settle it
   stays `unknown`, and so does the VVX until D8 shows whether 6.4.7
   trusts ISRG Root X1.
