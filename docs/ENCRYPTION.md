# Encryption at Rest

FCP seals the secrets it must be able to read back in plaintext, so a copy of
the database (backup, replica, leaked dump) does not hand an attacker working
SIP credentials, trunk passwords, conference PINs or webhook signing keys.
Values that are only ever *compared* (user login passwords, voicemail PINs,
API tokens, provisioning tokens) are already stored as one-way hashes and are
not part of this.

## Model

Envelope encryption with two key tiers:

```
KEK  (local master key, AWS KMS or Cloud KMS)   never stored in the database
 └─wraps─▶ DEK  (AES-256, in data_encryption_keys, stored only wrapped)
            └─seals─▶ column values   enc:v1:<dek id>:<base64 nonce+ciphertext>
```

- **Cipher**: AES-256-GCM, random 96-bit nonce per value, DEK id bound as
  associated data (a ciphertext cannot be re-labelled to another key).
- **Sealed columns**: `users.digest_password`, `users.sip_ha1_hash`,
  `users.sip_provisioning_password`, `trunks.auth_password`,
  `conference_meetings.guest_pin` / `host_pin`, the `secret` and a rotation's
  `previous_secret` inside `webhook_endpoints.endpoint_json`, and each tenant's pseudonym key in
  `subject_pseudonym_keys.secret` (`docs/COMPLIANCE.md`: subject erasure). The list is `SEALED_COLUMNS` in
  `crates/fcp-storage-postgres/src/encryption.rs` and is reported by the
  status endpoint.
- **Self-describing values**: a column may hold legacy plaintext and
  ciphertext side by side. Reads pass plaintext through; writes always seal.
  Nothing has to be migrated before enabling encryption.
- **Key ring**: every DEK ever created stays in `data_encryption_keys` for
  reads; exactly one is `active` and seals new writes. Nodes that see a DEK
  they have not loaded (another node rotated) refresh the ring once before
  failing.
- **Fail closed**: a backend *without* encryption configured that reads a
  sealed value returns an error rather than a wrong credential. A master key
  that does not match the key the active DEK was wrapped with fails at
  startup with a clear message (the KEK id is a fingerprint of the key).

Code: `crates/fcp-crypto` (cipher, providers, settings),
`crates/fcp-storage-postgres/src/encryption.rs` (key ring, re-seal),
`crates/fcp-core/src/encryption.rs` (`EncryptionStore` contract).

## Enabling

Every binary that opens the database reads the same environment:

| Variable | Meaning |
|---|---|
| `FCP_ENCRYPTION_PROVIDER` | `none` (default), `local`, `aws-kms` or `gcp-kms` |
| `FCP_MASTER_KEY` | `local`: base64 of 32 random bytes (`openssl rand -base64 32`) |
| `FCP_MASTER_KEY_FILE` | `local`: path to a file containing that base64 string (mounted secret) |
| `FCP_AWS_KMS_KEY_ID` | `aws-kms`: key id, ARN or alias; credentials/region from the standard AWS chain (`AWS_ENDPOINT_URL_KMS` for a private endpoint) |
| `FCP_GCP_KMS_KEY` | `gcp-kms`: `projects/<p>/locations/<l>/keyRings/<r>/cryptoKeys/<k>`; credentials from Application Default Credentials |
| `FCP_GCP_KMS_ENDPOINT` | `gcp-kms`: another endpoint than `https://cloudkms.googleapis.com` (a private one) |

Setting `FCP_MASTER_KEY` without a provider selects `local`, which stays the
default the compose stack ships with. Both KMS providers are cargo features
(`fcp-storage-postgres/aws-kms`, `fcp-storage-postgres/gcp-kms`), and every
published image is built with both, so moving to KMS is a change of
environment and not of image. In both, the KMS key never leaves the cloud:

- **`aws-kms`** uses `GenerateDataKey` for new DEKs, `Decrypt` to unwrap and
  `Encrypt` to rewrap. The node needs `kms:GenerateDataKey`, `kms:Decrypt`
  and `kms:Encrypt` on the key.
- **`gcp-kms`** makes a DEK locally and wraps it with the key's `encrypt`,
  unwrapping with `decrypt`. Both carry CRC-32C checksums that the service
  verifies and answers, so a key damaged in transit is refused. The node
  needs `roles/cloudkms.cryptoKeyEncrypterDecrypter` on the key. On a GCE VM
  the VM's service account must have the `cloud-platform` scope: with the
  default scopes the metadata server hands out a token that KMS refuses for
  "insufficient authentication scopes".

Each process unwraps the key ring once when it starts, and again only when
it meets a key it has not loaded. Reading a secret never calls KMS.

**A KMS that does not answer** at startup, whether a connection failing,
a timeout, a throttle, a 5xx or a metadata server not answering yet, is
retried for 60 seconds with a growing delay, each attempt logged, before the
process exits naming the key and the error. **A KMS that refuses**, whether
no permission, a disabled or destroyed key, or a key pending deletion, fails
at once with KMS's own words. A running node keeps its ring in memory, so a
KMS that becomes unreachable stops nothing until the node restarts.

**In the compose stack** the provider and its key come from `.env`, through
one `x-encryption` block every service that opens the database merges:

```bash
FCP_ENCRYPTION_PROVIDER=gcp-kms   # local (the default), gcp-kms or aws-kms
FCP_GCP_KMS_KEY=projects/<p>/locations/<l>/keyRings/<r>/cryptoKeys/<k>
# or
FCP_AWS_KMS_KEY_ID=arn:aws:kms:<region>:<account>:key/<id>
AWS_REGION=<region>
```

- On a GCE VM or an EC2 instance the services use the machine's own
  account, and nothing else is set.
- Elsewhere, put a Google service account key file in the `fcp-certs`
  volume and set `GOOGLE_APPLICATION_CREDENTIALS=/var/lib/fcp/certs/<file>.json`,
  or set `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`.
- A variable left out of `.env` is not passed at all, so an SDK never sees
  an empty value.
- The `certs` service makes `master.key` only for `local`, and keeps one
  already there whatever the provider.
- A KMS service ignores `FCP_MASTER_KEY_FILE`, which compose names for
  every service.

**Moving a compose stack from local to KMS:**

1. Make the KMS key and grant the VM's account (above).
2. In `.env`, set the provider and the key, and
   `FCP_PREVIOUS_MASTER_KEY_FILE=/var/lib/fcp/certs/master.key`. Then
   `docker compose up -d` to restart every service.
3. `POST /api/v1/system/encryption/rewrap`. The answer must list no
   `unreadable` keys.
4. Remove `FCP_PREVIOUS_MASTER_KEY_FILE` from `.env`, `docker compose up -d`,
   and take a backup.
5. Delete `master.key` from the certs volume. The services mount it
   read-only, so use a throwaway container:
   `docker run --rm -v <project>_fcp-certs:/c alpine rm /c/master.key`.
   The key now opens only backups taken before step 4, so keep one offline
   copy with those backups until they age out.

Moving back to local, or between clouds, is the same with the roles swapped:
under `local` the `certs` service makes a new `master.key`, and the old KMS
key is the previous one.

Backups and restores under KMS carry no key file and check the key's access
instead (`docs/BACKUP_AND_RESTORE.md` §4.4).

On first start with encryption enabled the backend creates the initial DEK.
From then on new writes are sealed. To seal what is already stored:

```
POST /api/v1/system/encryption/reencrypt      # platform admin
```

## Operating

**System › Encryption** in the admin UI, for platform administrators, shows
all of this and does it:
- the provider, the KEK, the active key and the recovery key;
- every service's `kek` check (below);
- the key ring, each key with the KEK that wraps it now (another KEK's in
  amber, waiting for a rewrap), when it was made, and whether the recovery
  key holds a copy;
- the sealed columns.

Rotate, Re-encrypt and Rewrap are each confirmed, and their answers shown,
Rewrap's with any key no KEK here opens. The provider is not chosen there:
every service must know it before it can read the database, so it is set in
the deployment's environment.

| Endpoint (platform admin) | Effect |
|---|---|
| `GET /api/v1/system/encryption` | provider, KEK id, active DEK, all DEK ids, the ring's keys (`keys`: id, wrapping KEK, created, active, recoverable), sealed columns, recovery recipient |
| `POST /api/v1/system/encryption/rotate` | new DEK becomes active; old ones stay for reads |
| `POST /api/v1/system/encryption/reencrypt` | rewrite every plaintext or old-DEK value with the active DEK; returns counts per column |
| `POST /api/v1/system/encryption/rewrap` | move every DEK the previous KEK wraps to the current one; returns `rewrapped`, `already_current` and the ids of any key neither KEK here unwraps (`unreadable`) |
| `POST /api/v1/system/encryption/seal` | seal one value (`{"value": "…"}` → `{"sealed": "enc:v1:…"}`) for a credential that lives in a configuration file rather than a column — today the E911 validator's bearer token (`docs/E911.md`). The value is neither stored nor logged |

**Watching the KEK.** A running node keeps its key ring in memory, so a
key manager that stops answering stops nothing until the node restarts, when
it cannot come back. To hear of it before then:
- Every process with encryption on wraps and unwraps a fixed test key
  through its KEK every fifteen minutes (`FCP_KEK_CHECK_SECS` changes this),
  on its own task.
- Its service beacon reports the answer as the `kek` check (not required: a
  failing KEK makes the service *degraded* on the Services page, never
  unready). The check's error names the KEK, then the key manager's words.
- The admin says `system.kek_unreachable` once when a service's check starts
  failing, and `system.kek_recovered` once when it answers again, for sites'
  services too.
- `fcp_kek_ok{id,kind,site}` on the admin's `/metrics` is 1 or 0 per
  service.

For a local key the check is free and always passes.

**Rotation** is two steps: rotate, then reencrypt once every node has picked
up the new ring (they do so lazily on the first unknown-DEK read, or at
restart). Old DEKs can be deleted from `data_encryption_keys` only after a
re-encrypt pass reports `already_current` for everything.

**Changing the master key / KMS key** is not a rotate: existing DEKs are
wrapped by the old KEK. A node also given the KEK it is moving from reads the
keys either wraps. The old key is named by:

- `FCP_PREVIOUS_MASTER_KEY` (or `FCP_PREVIOUS_MASTER_KEY_FILE`) for a local
  key;
- `FCP_PREVIOUS_AWS_KMS_KEY_ID` for AWS KMS;
- `FCP_PREVIOUS_GCP_KMS_KEY` for Cloud KMS.

Moving between local and either KMS, or between the clouds, works the same
way.
The move:

1. Give every node the new key (`FCP_MASTER_KEY`, `FCP_AWS_KMS_KEY_ID` or
   `FCP_GCP_KMS_KEY`) and the old one as the previous, and restart them.
   A node with the new key alone refuses to start while the active DEK is
   wrapped by the old.
2. `POST /api/v1/system/encryption/rewrap` once: each old DEK is unwrapped
   with the previous KEK and wrapped with the new one. The values sealed
   with them are not touched — a DEK's material does not change, only what
   wraps it — so this is quick however many secrets there are. Its answer
   lists any key neither KEK unwraps.
3. Remove the previous key from every node's environment and restart.

The old key is needed until step 2 has run; keep it in the recovery plan
until then. Both clouds' automatic key rotation keeps older key versions
decryptable behind the same key name and needs none of this. Moving to
another KMS key, or between local and KMS, does.

**The recovery key** is a second way back to the secrets that does not
depend on the KEK. Losing the KEK loses every secret:
- a destroyed KMS key version (Cloud KMS keeps one 30 days by default, AWS
  7 to 30 days);
- a closed cloud account or a lost project;
- a local `master.key` lost with no copy.

To set one up:

1. Make an age key pair off the box, and keep the file it writes offline,
   as a downloaded master key would be kept:
   ```bash
   age-keygen -o fcp-recovery.key      # prints "Public key: age1…"
   ```
2. Give every service the public half: `FCP_RECOVERY_RECIPIENT=age1…`
   (compose's `.env`), and restart.

From then on:
- Every data encryption key is also wrapped to that recipient, in
  `data_encryption_keys.recovery_wrapped`, by the first node that loads
  the ring with it set. That includes keys made before it was set, and
  every key made after.
- A new recipient wraps every key again.
- The private half never touches the box.
- `GET /api/v1/system/encryption` and the Backups page show the recipient.

To recover, with the KEK gone:

1. Point every service at a new KEK: a new local key, or another KMS key.
   In compose, set `.env` back to `local` and start the `certs` service,
   which makes a new `master.key`.
2. Run the recovery once against the database, with the services stopped:
   ```bash
   docker compose up -d postgres
   docker compose run --rm --no-deps -v $PWD/fcp-recovery.key:/recovery.key:ro \
     fcp-admin /app/fcp-admin --recover /recovery.key
   ```
   - It unwraps each key with the identity and wraps it under the new KEK.
   - It prints how many it recovered and the id of any it could not open.
   - It exits 1 if any are left.
   - The values sealed with the keys are untouched.
3. Start the stack. Remove the identity file from the box.

The recovery key works with a local master key too, as a second way back
besides the downloaded key.

**Backups**: the database alone is not enough to read secrets. Keep the master
key (or KMS key access) in your recovery plan. Under KMS a restore needs the
restoring host's account granted on the key, and checks it before anything
starts (`fcp-admin --check-kek`, `docs/BACKUP_AND_RESTORE.md` §4.4).

## Not covered

- Media at rest (recordings, voicemail audio, TTS cache) — file-system or
  object-store encryption is the deployment's responsibility.
- Redis (registrations, presence, cluster state) — no long-lived secrets.
- Transport encryption (TLS/SRTP) is separate and already supported.
