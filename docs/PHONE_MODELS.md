# Phone models: a catalog for the platform and each tenant

Designed 2026-12-31. Status: agreed 2027-01-01 on every recommendation (§9); M1 done (v0.25.920), M2 done (v0.25.921), M3 done (v0.25.922), M4 done (v0.25.923): complete.

## 1. What happened

Re-adding a Polycom VVX 250 on D8 took an hour. The device was saved and
looked right, but the phone got no configuration. There were three causes,
and only one of them was the phone's:

1. The MAC was pasted from the label with `\tVVX` after it, and the API kept
   it. That is fixed by #689 (v0.25.918), which checks MACs.
2. The URL was given the device's `fcp_…` provisioning token in place of the
   tenant's key. #689 makes the token dialog say what the token is.
3. The model was typed as `Poly VVX 250`. The only Polycom template,
   `polycom-starter`, is for `VVX*`, so no template matched. The phone's
   own file was answered 404 (`not_served`), with nothing on the device
   page to say why. Typing `VVX 250` fixed it.

The third is the design problem. A device's model is free text, and the
template, firmware target and pending-phone match all hang off that text by
glob. Nothing tells the person typing it which spellings work. The device
form has no template field at all, though the API takes
`config_template_id`.

## 2. What exists

- **`devices.model`**: free text. With `devices.vendor` (an enum: Polycom,
  Yealink, Cisco, Grandstream, Fanvil, Snom, Generic), it picks a template
  when the device names none (`pick_template`: the vendor's template whose
  `model_pattern` matches, then the vendor's template with no pattern, then
  a Generic one). When the device has no model, the model a phone's
  User-Agent or file name reports (`PhoneIdentity`) is used.
- **Templates** (`config_templates`): each belongs to one tenant. The six
  starters (`builtin_templates()`) live in code and are copied into a
  tenant from `/config-templates/library`. A fix to a starter reaches no
  tenant that already copied it. Templates are journaled and synced to
  sites (migration 079).
- **Device capabilities** (`max_lines`, `supports_video`, `supports_blf`,
  `codec_support`, `line_keys`) are set per device, by hand or not at all.
  The VVX 250 on D8 reads `max_lines = 1`, with no BLF, though the phone
  has four line keys.
- **Firmware targets** (`firmware_targets`) also match by vendor and
  `model_pattern`.
- **Pending phones** carry the vendor and model a fetch reported. Claiming
  one copies that model onto the device, spelled the way the phone spells
  it (`VVX_250` from a User-Agent, folded by `model_matches`).
- **Prompts** already have the shape wanted here: a platform row with no
  tenant, a tenant's copy that overrides it, and Restore by deleting the
  copy (TENANT_SCOPE phase 2, migration 133).

## 3. The model

### 3.1 A phone model

A **phone model** is one row of `phone_models`:

| Field | Meaning |
|---|---|
| `id` | `pm-<uuid>` |
| `tenant_id` | null for the platform's; else the tenant's own |
| `vendor` | the `PhoneVendor` enum |
| `name` | what people pick and what is shown: `VVX 250`, `T54W` |
| `aliases` | other spellings that name it: the User-Agent's `VVX_250`, the marketing `Poly VVX 250`. Matching folds case, spaces, `-` and `_`, as `model_matches` does today |
| `line_keys` | line keys on the phone, the most lines a device of it is given |
| `blf`, `video`, `sidecar` | what it can do; copied to a new device as its defaults |
| `template_id` | the template a device of this model gets when it names none; null is "pick by vendor and pattern", as now |
| `overrides` | on a tenant's row only: the platform model it stands in for |
| `hidden` | on a tenant's override only: the platform model is not offered to this tenant |
| `discontinued` | still matched, not offered for new devices |

A platform model and a tenant's model never share a name within a vendor.
A tenant overrides a platform model by a row of its own that names it
(`overrides`). That row carries the tenant's template or hides the model,
as a prompt override does. Deleting the override restores the platform's.

### 3.2 The catalog a tenant sees

A tenant's catalog is the platform's models, less those it hides, with its
overrides applied, plus its own models. One function, `catalog_for(tenant)`,
builds it, and the API, the form and provisioning all read it.

### 3.3 A device names its model

`devices.phone_model_id` names the catalog entry. `devices.model` stays as
the text a phone reported or an import carried. It is shown when no entry
matched and is never used to pick a template once an entry is named.

The template a device gets becomes, in order:

1. the device's own `config_template_id`;
2. its phone model's `template_id` (the tenant's override first);
3. today's pick by vendor and pattern, against the model's name and its
   aliases rather than the free text.

When none applies, the device page says so beside the model ("No template
for this model: the phone will get no configuration"), and so does a
fetch's outcome (`not_served` gains `no_template`).

### 3.4 Platform templates

The same two layers for templates: `config_templates.tenant_id` becomes
nullable, and a platform template is offered to every tenant. The starters
are seeded as platform templates once, instead of being copied into each
tenant, so a fix to the Polycom starter (TLS, say) is made once. A tenant
may copy one to change it. Its copy then overrides the platform's for that
tenant, and Restore deletes the copy. A tenant's existing copies of the
starters stay as they are: theirs.

### 3.5 Phones found by what they report

A pending phone, an import row and a device without a model are matched to
a catalog entry by vendor and alias (`PhoneIdentity` against `aliases`). A
phone that reports a model the catalog lacks is still claimable. Its model
is kept as text, and the Pending page offers "Add to catalog" with the
reported spelling as the first alias.

## 4. Who may do what

- A **platform administrator** manages platform models and platform
  templates (`/api/v1/system/phone-models`, `/api/v1/system/config-templates`).
  A change reaches every tenant at once.
- A **tenant administrator** (`device_update`) manages the tenant's own
  models and overrides (`/api/v1/phone-models`) and sees the merged
  catalog. They cannot change a platform row.
- **Read**: `device_read` sees the catalog it may pick from.

## 5. The UI

- **Devices › Add/Edit**: Vendor, then Model as a dropdown of the tenant's
  catalog for that vendor (current models first, then discontinued ones,
  then "Other…", which keeps free text and warns that no template may
  match). A Template field shows "Automatic: polycom-starter" with the
  template that will be used, or a chosen one.
- **Devices list**: the model column shows the catalog name, and a mark on a
  device whose model matches no entry or whose template is none.
- **Provisioning › Phone models**: for a tenant, the catalog with
  platform rows marked, Hide, Override template, and Add model. For a
  platform administrator, the same page edits the platform's rows.
- **Phone templates page**: platform templates marked, Copy to edit,
  Restore.

## 6. Sites

Platform models and platform templates are synced to every site; a
tenant's are synced to its sites, through the journal as templates are
today. A site's admin refuses writes to both (`managed_by`).

A platform row has no tenant, and the journal is read by tenant, so its
trigger writes one entry for each tenant that has a site. A tenant whose
first site enrolls later gets the platform's rows in the snapshot.

## 7. Moving existing data

One migration, run once:

- Seed the platform catalog from what FCP knows: the models the six
  starters cover and the models in `PhoneIdentity`'s tests, with their
  User-Agent spellings as aliases. §9 Q2 asks how far to go.
- Seed the platform templates from `builtin_templates()`.
- For every device, set `phone_model_id` where its vendor and model match
  an entry by name or alias. Leave it null where nothing matches, and
  list those devices on the Devices page ("12 devices name a model the
  catalog lacks").
- Nothing about what a phone is served changes for a device that already
  gets a template. The pick in §3.3 falls back to today's rule.

## 8. Phases

- **M1**: the catalog. `phone_models` (migration 212), `catalog_for`, the
  seed, the two route sets, `phone_model_id` on devices with the match at
  migration, the device form's dropdown and template field, and the
  `no_template` outcome.
  Done in v0.25.920: migration 212 (35 platform models across the six
  vendors), `fcp_core::phone_model` (`catalog_for`, `find_in_catalog`,
  `template_for`), `/api/v1/phone-models` and `/api/v1/system/phone-models`,
  the Devices form's Vendor, Model and Template fields with "Other…" and
  "Use the model's defaults", the Phone models page, and `no_template` in
  the fetch log. Two things came forward from M2 and M3, as they cost
  nothing apart: a tenant's model or override may name one of the
  tenant's own templates (step 2 of §3.3; a platform model names none
  until M2), and a device made or edited with a `model` the catalog
  answers to is given that entry. Existing devices were matched at
  migration; devices a phone's registration or a claim names are still
  matched in M3.
- **M2**: platform templates. Nullable `tenant_id`, the starters seeded
  once, overrides and Restore, the template pick of §3.3 reading the
  model's template, the Phone templates page.
  Done in v0.25.921: migration 213 (`config_templates.tenant_id` nullable,
  `overrides` set to null when the platform's is deleted, `builtin` and
  `builtin_body`), the starters seeded by the store at start and brought up
  to each release's while unchanged, `templates_for_tenant` (its own, then
  the platform's it has not copied; at a tie its own first), a device or
  model naming a platform template getting the tenant's copy,
  `/config-templates/{id}/copy`, Restore moving what named the copy back,
  `/api/v1/system/config-templates` with reset, platform models naming
  platform templates, and the Phone templates page's origins, Copy to edit,
  Restore and platform view. A tenant's copy reaches a site as the site's
  own until M4.
- **M3**: matching what phones report. Pending phones, imports and claims
  matched by alias, and "Add to catalog".
  Done in v0.25.922: the pending list's `phone_model_id` and `phone_model`,
  a claim's and an import row's entry (named, else by vendor and model,
  with the model's capabilities, a named entry of another vendor refused),
  a device's entry from the model its registration or fetch reports where
  it has none (capabilities untouched; `DeviceStore::note_reported_model`
  and the Postgres store matching after a registration), "Add to catalog"
  on a pending phone the catalog lacks, and the Devices page's count of
  devices whose model the catalog lacks.
- **M4**: sites. Both tables journaled and synced, and refused at a
  site's admin.
  Done in v0.25.923: `phone_models` in the sync tables, and both tables'
  trigger `fcp_sync_journal_platform` (migration 214) journaling a
  platform row under every tenant with a site and a tenant's under the
  tenant; the snapshot carrying the platform's templates and models before
  the tenant's, the feed a platform row to any tenant, a copy with its
  `overrides`; the link putting and deleting models; `phone-models`,
  `system/phone-models` and `system/config-templates` refused at a site's
  admin. The platform's starters and seeded models have the same ids
  everywhere, so the cloud's replace a site's own seed. A site enrolled
  after a platform change takes it in its snapshot.

## 9. Questions

All eight were agreed on their recommendations on 2027-01-01.

1. **Can a tenant override a platform template, or only add its own?**
   Recommended: override, as prompts do, so a tenant can fix a starter for
   itself while the platform's stays the default for everyone else.
2. **How large is the seeded catalog?** Recommended: the models the
   starters are written for and that FCP has User-Agent tests for (a few
   dozen across the six vendors), not every model each vendor sells. Others
   are added by an administrator.
3. **Does choosing a model set the device's capabilities?** Recommended:
   yes for a new device (line keys, BLF and video as the model's defaults),
   and never silently for an existing one. The edit form offers "Use the
   model's defaults".
4. **What happens to free text?** Recommended: keep "Other…" with a
   warning, since an unlisted phone must still be addable, rather than
   refusing any model not in the catalog.
5. **Does a firmware target name a catalog model?** Recommended: yes,
   optionally, beside its pattern. A target naming models is exact, and a
   pattern still works for a family.
6. **Who may add to the platform catalog?** Recommended: platform
   administrators only. A tenant's own models never reach another tenant.
7. **Are platform templates shown to a tenant in full?** Recommended: yes,
   read-only. They contain no secrets, only the variables, and a tenant
   needs to read one to decide whether to copy it.
8. **Should the provisioned transport be chosen per model or template?**
   Today `api.provisioning.sip_transport` is one setting for the
   platform (UDP unless set), which is why the VVX 250 on D8 registered
   over UDP while the apps use TLS. Recommended: leave it platform-wide in
   this project. Make it a per-tenant choice in a follow-up, since TLS also
   needs the phone to trust the server's certificate, which varies by
   model and firmware. Designed as `docs/PROVISIONING_TRANSPORT.md`.
