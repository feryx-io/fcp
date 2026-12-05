# Keys and secrets in a cloud key manager

Designed 2026-12-04; every recommendation in §7 agreed 2026-12-04.

D8 asked where a provider's API key goes when a tenant types it into the
admin, and whether FCP should be able to keep its secrets in GCP's or AWS's
secret manager. The short answers are that the key is sealed in Postgres, and
that the weak point is not where the secrets are but where the key that opens
them is kept. This project lets an installer keep that key in Cloud KMS or AWS
KMS, and keep the secrets a binary needs at startup in GCP Secret Manager or
AWS Secrets Manager.

Both are options. A deployment that uses neither keeps working as it does
today: the local master key stays the default, is fully supported, and is
what the compose stack makes on first boot. Nothing in this project makes a
cloud account a requirement for running FCP.

## 1. What there is

FCP's secrets fall into two groups that are stored differently.

**Secrets typed into the admin.** Trunk passwords, SIP digest hashes, webhook
signing secrets, SSO client secrets and SAML keys, SMTP relay passwords,
backup destination passwords, RTMP stream keys, speech provider keys,
zero-touch accounts, the E911 validator token, and now PSTN provider
credentials. They are stored in Postgres, encrypted with envelope encryption
(`docs/ENCRYPTION.md`):

```
KEK  (the master key)                 never in the database
 └─wraps─▶ DEK  (data_encryption_keys, stored wrapped)
            └─seals─▶ a column value   enc:v1:<dek id>:<nonce+ciphertext>
```

- `crates/fcp-crypto` has the `Kek` trait and two providers:
  - `LocalKek`, a 32-byte key read from `FCP_MASTER_KEY` or
    `FCP_MASTER_KEY_FILE`. Its id is `local:<fingerprint>`.
  - `AwsKmsKek`, behind the `aws-kms` cargo feature. Its id is
    `aws-kms:<key id>`. It uses `GenerateDataKey`, `Decrypt` and `Encrypt`, so
    the KMS key never leaves AWS.
- Every process unwraps the whole key ring when it starts, and again only when
  it meets a DEK it has not loaded. Reading a secret never calls the KEK.
- Rotating a DEK (`/system/encryption/rotate`), re-sealing every value
  (`/reencrypt`), and moving the ring from one KEK to another (`/rewrap`, with
  `FCP_PREVIOUS_MASTER_KEY*` or `FCP_PREVIOUS_AWS_KMS_KEY_ID` set) all exist.
  Moving from the local key to KMS is therefore already possible in the code.
- A site has its own master key. Secrets synced down the link are sealed again
  under the site's key on arrival (`docs/HYBRID_CONTROL_PLANE.md`), so a site
  can choose its key manager independently of the cloud.

What is missing on this side:

1. **No published image can use KMS.** `aws-kms` is a cargo feature that no
   Dockerfile turns on. An installer on AWS has to build their own images.
2. **There is no GCP provider.** Cloud KMS is what D8 and any GCP install
   would use.
3. **The compose stack assumes a local key.** `docker-compose.yml` hard-codes
   `FCP_ENCRYPTION_PROVIDER: local` and `FCP_MASTER_KEY_FILE` on every
   service. `make-certs.sh` makes `master.key` whenever it is missing.
   `restore.sh` refuses a backup whose certs volume holds no `master.key`.
   The backups page offers to download the master key, which a KMS deployment
   has none of.
4. **Nothing watches the KEK.** A node that cannot reach KMS at startup fails
   to start, which is right. But a running node whose KMS permission has been
   revoked says nothing until its next restart, when it cannot come back.
5. **There is no page for it.** The encryption routes exist, but the admin UI
   shows none of them: which provider is in use, the key ring, rotate, rewrap.
6. **Losing a KMS key loses every secret.** Today a local key can be
   downloaded and kept offline. A KMS key cannot, by design. Nothing offers a
   way back if the KMS key is destroyed or the cloud account is lost.

**Secrets a binary needs before it can reach the database.** The database
password, the tokens services use to call each other (fifteen in the compose
`.env`: `FCP_ADMIN_AUTH_TOKEN`, `FCP_CALL_MANAGER_API_TOKEN` and so on), the
session signing key, the conference join secret, the cluster secret, and key
files such as APNs `.p8` and the FCM service account. They reach a binary
through environment variables, `${NAME}` references in its TOML
(`fcp_core::config::parse_toml`), or a file path. In the compose stack they
sit in `.env`, which D8's `setup.sh` fills from `/opt/d8/secrets.env`, a
root-only plain-text file.

What is missing on this side: there is no way to name a secret that lives in
a secret manager. The only options are the value itself or a file holding it.
Kubernetes and ECS can inject secrets from a manager into the environment
themselves, so this gap is felt on VMs and in the compose stack, which is how
FCP is installed today.

## 2. What was considered and not chosen

**Storing the admin's secrets in Secret Manager, one entry per secret.** This
was the first idea, and it is the wrong one for these secrets:

- A read becomes a network call. Several are on the call path (a trunk's
  password, a SIP digest hash).
- The database and the manager can disagree. A database restored to last
  Tuesday points at secrets as they are today, or at ones since deleted.
- Sites receive secrets over the link and seal them under their own key. With
  per-secret entries, either the site reaches the cloud's manager, which
  breaks survivability, or the site needs a manager of its own.
- Each secret costs money per month and per access, and tenants can make
  thousands of them.

Envelope encryption with the KEK in KMS gives the same protection: a copy of
the database, disk or backup cannot be read without permission to call KMS,
which is granted by IAM and audited per call. The database stays the single
place secrets live, and backup, restore, sites and rotation keep working as
they do.

**Rendering `.env` from Secret Manager on the host at boot.** A boot script
could fetch every secret into a tmpfs file before `docker compose up`. That
works for compose only, writes the secrets to a file again (in memory, but
readable by root and by anything that mounts it), and leaves every other way
of running FCP without the option. §3.4 does this for the one thing FCP's
binaries cannot read themselves, Postgres's own password, and nothing else.

## 3. The model

### 3.1 The KEK providers

`EncryptionSettings` gains `GcpKms` beside `Local` and `AwsKms`:

| Variable | Meaning |
|---|---|
| `FCP_ENCRYPTION_PROVIDER` | `none`, `local` (the compose default), `aws-kms`, `gcp-kms` |
| `FCP_GCP_KMS_KEY` | `gcp-kms`: `projects/<p>/locations/<l>/keyRings/<r>/cryptoKeys/<k>` |
| `FCP_PREVIOUS_GCP_KMS_KEY` | while moving away from a Cloud KMS key |

- **`GcpKmsKek`**: Cloud KMS has no `GenerateDataKey`. The DEK is made locally
  (`fcp_crypto::cipher::generate_dek`, as `LocalKek` does) and wrapped with the
  key's `encrypt`, and unwrapped with `decrypt`. The ciphertext names the key
  version it was made with, so Cloud KMS's own key rotation (a new primary
  version on a schedule) needs nothing from FCP: older versions keep
  decrypting until they are destroyed. The id is `gcp-kms:<key name>`.
- **Credentials** come from each cloud's standard chain and are never in FCP's
  configuration. On a GCE VM or GKE that is the metadata server; on EC2, ECS
  or EKS the instance or task role. Anywhere else it is a credential file
  named by `GOOGLE_APPLICATION_CREDENTIALS` or the AWS profile. Containers on
  a GCE VM reach the metadata server through Docker's bridge as they are. On
  EC2 the instance metadata's hop limit must be 2 for a container to reach
  it, and the guide says so.
- **The permission needed** is narrow. GCP: `roles/cloudkms.cryptoKeyEncrypterDecrypter`
  on that one key. AWS: `kms:Encrypt`, `kms:Decrypt`, `kms:GenerateDataKey`
  on that one key. The guide gives both as a policy to paste.
- **Both providers are built into every published image** (Q3), so moving to
  KMS is a change of environment, not of image.
- **The protection level is the installer's choice at the key.** A Cloud KMS
  key can be software, HSM or external (EKM); an AWS key can sit in a custom
  key store backed by CloudHSM. FCP sees no difference.

**On a box outside any cloud**, a cloud KMS still needs a credential on disk,
a service account key or an access key. That is still better than a master
key on disk:

- the credential can be scoped to decrypting with one key;
- it can be revoked at once;
- every use is logged;
- a backup or a copied database does not carry it.

But it is not the gain it is on a cloud VM, and the guide says so plainly.
Local stays the right choice for an installer who wants no cloud dependency.

### 3.2 Watching the KEK

Every service's beacon (`docs/SERVICES.md`) gains a `kek` check for a
binary that opens the database with encryption on:

- Every 15 minutes the binary wraps and unwraps a fixed 32-byte test value
  through its KEK. For `local` this is free and always passes.
- A failure marks the check failing on the Services page and raises
  `system.kek_unreachable` once per failure. A running node keeps working,
  because its key ring is already in memory. The warning is that it will not
  come back after a restart.
- `fcp_kek_ok{service}` goes on `/metrics`.

Cost: about 3,000 KMS operations a month per service. At the providers'
published prices that is cents per month for the whole stack.

**At startup**, a KMS that does not answer is retried for 60 seconds, then the
binary exits naming the key and the error (Q11). Compose restarts it.

### 3.3 Moving a deployment, backups and the page

**Moving from local to KMS** uses the rewrap that exists:

1. Make the KMS key and grant the VM's service account or role.
2. Set `FCP_ENCRYPTION_PROVIDER` and the key on every service, with
   `FCP_PREVIOUS_MASTER_KEY_FILE` pointing at the current `master.key`.
   Restart.
3. `POST /system/encryption/rewrap`, or the Encryption page's Rewrap button.
   The answer must list no `unreadable` keys.
4. Remove the previous key from every service and restart. Take a backup.
5. Delete `master.key` from the certs volume. It now opens only backups taken
   before step 4, so keep one offline copy with those backups until they age
   out.

Moving back to local, or between clouds, is the same with the roles swapped.

**Compose** reads the provider from `.env`:
- `FCP_ENCRYPTION_PROVIDER=${FCP_ENCRYPTION_PROVIDER:-local}` and the KMS key
  variables pass through to every service that opens the database.
- `make-certs.sh` makes `master.key` only when the provider is `local`.

**Backups**:
- The manifest already records the KEK id. A `gcp-kms:` or `aws-kms:` id tells
  `restore.sh` and `fcp-backup` that no key file is expected. Instead of
  checking a fingerprint, they check that this host can decrypt the active
  DEK through KMS, and refuse with the key's name and the error if it cannot.
- The backups page shows "the master key is in Cloud KMS: <key name>" in
  place of the download, with the recovery key's state (below).
- A restore into another project or account needs that account granted on
  the key, and the guide says so.

**The recovery key** (Q4). With KMS, there is no copy of the key to keep
offline, so losing the key loses every secret:
- a destroyed key version (Cloud KMS waits 30 days by default, AWS 7 to 30);
- a closed account;
- a lost project.

An installer may give FCP an age public key (`FCP_RECOVERY_RECIPIENT`,
`age1…`):
- Every DEK is then also wrapped to that key, in a new
  `data_encryption_keys.recovery_wrapped` column.
- The private half never touches the box: the installer keeps it offline, as
  they would keep a downloaded local key today.
- `fcp-admin recover --identity <file>` unwraps the DEKs with it and wraps them
  under whatever KEK the node has now. That is a rewrap whose source is the
  recovery key.
- A DEK made before the recipient was set is wrapped to it the first time a
  node with the recipient loads the ring.

The recovery key is optional and works with a local master key too, where it
gives a second way back besides the downloaded key.

**System › Encryption** in the admin UI, for platform administrators. The
page shows:
- the provider and KEK id;
- the key ring (each DEK's id, KEK, created, active);
- the sealed columns;
- the `kek` check from every service;
- whether a recovery key is set.

It offers Rotate, Re-encrypt and Rewrap, each confirmed. Rewrap shows its
answer with any unreadable keys. The provider itself is not chosen on the page
(Q12): every binary must know it before it can read the database, so it
belongs to the deployment's environment.

### 3.4 Secrets named in a secret manager

A value can name a secret instead of holding it:

```
gcp-sm://projects/<project>/secrets/<name>                 the latest version
gcp-sm://projects/<project>/secrets/<name>/versions/<v>
aws-sm://<name or ARN>                                     AWSCURRENT
aws-sm://<name or ARN>#<json key>                          one key of a JSON secret
```

- **Where a reference may appear** (Q7):
  - any environment variable a binary reads;
  - anything a `${NAME}` in its TOML resolves to;
  - a literal string in the TOML.
- **When it is resolved:** once, at startup. `fcp_core::secrets` runs first in
  every binary's `main`, before the Tokio runtime and before configuration is
  read:
  1. It finds every environment value that is a reference.
  2. It fetches them, in parallel, on a short-lived runtime of its own.
  3. It puts the values in the process's environment.
  4. The runtime then starts as it does today.

  TOML literals are resolved inside `parse_toml` through the same client. A
  value is held in memory only and is never written to disk or logged.
- **File secrets** (Q9): a `*_FILE` variable may hold a reference, for files
  FCP reads itself: the master key file (for `local` with the key kept in
  Secret Manager), APNs `.p8` keys, the FCM service account. These are read
  through one helper, `fcp_core::secrets::read_file_or_secret`. TLS
  certificates and keys stay files: they are made on the box by the certs
  service or certbot and renewed there.
- **Credentials** come from the same chain as KMS (§3.1). The permission is
  `roles/secretmanager.secretAccessor` on the named secrets, or
  `secretsmanager:GetSecretValue`.
- **A secret that cannot be fetched** stops startup, naming the variable and
  the reference, after the same 60-second retry as KMS.
- **A changed secret** is read at the next restart (Q8). Nothing watches for
  new versions.
- **`--check-config`** fetches the references, so a missing secret or
  permission is found before a deploy and not during one.

**Postgres's own password.** The `postgres` container is not FCP's binary and
cannot resolve a reference. In compose, a one-shot `secrets` service (Q10)
runs before `postgres`:
- it resolves `POSTGRES_PASSWORD` into a tmpfs volume;
- `postgres` reads it through `POSTGRES_PASSWORD_FILE`;
- FCP's services take the same reference in `FCP_DATABASE_URL`'s password
  through `${…}`.

With a managed database (Cloud SQL, RDS) the password goes straight to the
binaries and this service is not needed.

**The installer**: `setup.sh` (and the D8 copy) gains `--secrets gcp|aws`. It
creates each `change-me` secret in the manager instead of in
`secrets.env`, writes references into `.env`, and grants the VM's service
account access to exactly those secrets. Without the flag it does what it does
today.

## 4. What an installer chooses

| | Admin's secrets | Startup secrets | On the box |
|---|---|---|---|
| Local (today, the default) | sealed in Postgres | `.env` | `master.key`, `.env` |
| KMS only | sealed in Postgres | `.env` | `.env` |
| KMS + secret manager | sealed in Postgres | references | nothing secret (on a cloud VM) |
| Local + secret manager | sealed in Postgres | references, master key included | nothing secret but the cloud credential |

Every row is supported and tested. The guide has a page per row, and sites
choose their own row.

## 5. Phases

**K0 — Stand-ins for both clouds (no FCP behaviour).**
Stand-ins serve the routes FCP uses, with each cloud's errors (permission
denied, key disabled, version destroyed, throttled). Both SDKs take an
endpoint override, so tests point them here. As with PSTN, neither cloud can
be in CI.

*Done (v0.25.732–733):* `crates/fcp-testkit/src/key_managers.rs`, one server
per cloud, since a node uses one cloud.
- **`StandInGcp`** serves:
  - Cloud KMS `:encrypt` and `:decrypt`, with CRC-32C checked and answered,
    AAD, and a named version or the primary;
  - Secret Manager `…/versions/<v|latest>:access`, with names returned by
    project number and `latest` skipping disabled versions;
  - the GCE metadata server's token at `GCE_METADATA_HOST`. Tokens carry the
    VM's scopes, so a VM with the default scopes gets a token that KMS
    refuses.
- **`StandInAws`** serves KMS `Encrypt`, `Decrypt` and `GenerateDataKey`
  (key id, ARN, alias or alias ARN; encryption context) and Secrets Manager
  `GetSecretValue` (name, ARN or partial ARN; stages; string or binary), over
  AWS JSON 1.1. The principal is the SigV4 access key; the signature is not
  checked.
- **Both** encrypt for real (AES-256-GCM under per-version material) and
  have grants per principal and op, rotation, disabled and destroyed
  versions, throttling and outages, and a call log.

Tested by `crates/fcp-testkit/tests/key_managers.rs`. The AWS half goes
through `aws-sdk-kms` and `aws-sdk-secretsmanager` themselves.

**K1 — Cloud KMS, and both clouds in the images.**
- `GcpKmsKek` and `EncryptionSettings::GcpKms` with
  `FCP_PREVIOUS_GCP_KMS_KEY`.
- The `aws-kms` and `gcp-kms` features on in every Dockerfile; the image size
  before and after written down.
- The 60-second startup retry.
- Proved: a stack on each stand-in seals and reads, and rewrap moves it from
  local to KMS and back.

*Done (v0.25.734):*
- **The client (Q2):** Google's official `google-cloud-kms-v1` 1.17 and
  `google-cloud-auth` (REST over reqwest, rustls), behind the `gcp-kms`
  feature of `fcp-crypto` and `fcp-storage-postgres`.
- **`GcpKmsKek`:**
  - a DEK made locally, wrapped with `encrypt` and unwrapped with `decrypt`;
  - CRC-32C sent and checked both ways;
  - its id is `gcp-kms:<key name>`, and a malformed key name is refused
    when the node starts;
  - credentials from Application Default Credentials.
- **Settings:** `FCP_ENCRYPTION_PROVIDER=gcp-kms`, `FCP_GCP_KMS_KEY`, and
  `FCP_GCP_KMS_ENDPOINT` for a private endpoint. `FCP_PREVIOUS_GCP_KMS_KEY`
  names the old key when moving.
- **Waiting:** `CryptoError::KekUnavailable` is now apart from `Kek`, for
  both clouds:
  - Unavailable: a connection, a timeout, a 429, a 5xx, a token not had, or
    AWS's `ThrottlingException`, `KMSInternalException`,
    `DependencyTimeoutException` and `KeyUnavailableException`.
  - Refused: everything else.

  `EncryptionState::load` retries the unavailable for `KEK_STARTUP_WAIT`
  (60 s, the delay doubling from 0.5 s to 10 s). It fails a refusal at once
  with KMS's words.
- **Images:** every Dockerfile whose binary opens the database (all but the
  API gateway) builds with `fcp-storage-postgres/aws-kms,…/gcp-kms`.
- **Proved** by `crates/fcp-storage-postgres/tests/kms.rs`, for each cloud:
  - a stack starts on KMS, and another node reads what it sealed;
  - one unwrap per key at start and none per read;
  - a rotation wraps with `Encrypt`;
  - the cloud's own rotation needs nothing;
  - rewrap moves local to KMS and back;
  - outages are waited out (three at Google, five at AWS, past the SDK's
    own three attempts);
  - a disabled key and a revoked grant fail inside 10 s, naming why;
  - the metadata server's narrow-scope token is refused for its scopes.

**K2 — Watching the KEK.** The beacon's `kek` check, `system.kek_unreachable`,
`fcp_kek_ok`. Proved by revoking the stand-in's permission under a running
stack: calls keep working, the check fails, and the node refuses a restart.

*Done (v0.25.735):*
- **The watch:** `fcp_storage_postgres::encryption::KekWatch`, registered
  when a key ring loads through `fcp_core::service_health::set_kek_status`.
  It is one process-wide status, as the beacon's SIP blocks are, so every
  binary that opens the database has the check without wiring of its own.
  - The status answers from memory.
  - When the last check is older than `KEK_CHECK_EVERY` (15 min, or
    `FCP_KEK_CHECK_SECS`), asking starts one check in its own task: a
    32-byte test key wrapped and unwrapped, within 30 s. A beat never waits
    on KMS, and a KMS that is down is not asked on every beat.
  - It logs a change both ways.
- **The beacon** records it as the `kek` check, not required: degraded,
  never unready.
- **The admin** compares each service's stored record with its new one in
  `ServiceRegistry::observe` (`kek_change`). It publishes
  `system.kek_unreachable` (service, kind, host, site, error) once when the
  check starts failing, and `system.kek_recovered` once when it answers
  again. `fcp_kek_ok{id,kind,site}` goes on `/metrics`.
- **Proved:**
  - `fcp-storage-postgres/tests/kms.rs`
    `a_running_node_notices_when_its_kek_goes`, on the AWS stand-in. Asked
    every 100 ms, KMS is asked at most once a second. With the grant
    revoked, the check fails naming the key and `AccessDeniedException`,
    reads still work and a restart is refused. With the grant back, both
    recover.
  - `fcp-cluster/tests/kek_check.rs`: a beacon reports the check, degraded
    and still ready.
  - `services.rs`: once per failure and once per recovery, sites kept apart,
    and the metric.

**K3 — The deployment and backups.**
- Compose's provider variables, and `make-certs.sh` under KMS.
- `restore.sh` and `fcp-backup` checking KMS access in place of a fingerprint.
- The backups page under KMS.
- The recovery key: migration, `FCP_RECOVERY_RECIPIENT`, `fcp-admin recover`.
- `docs/ENCRYPTION.md` and `docs/BACKUP_AND_RESTORE.md` rewritten for both
  providers, with the move procedure.
- Proved: a compose stack on the stand-in is backed up and restored, and a
  recovery restores the secrets with the KMS key gone.

Split in two: K3a the deployment and backups under KMS, K3b the recovery
key and the stack's proof.

*K3a done (v0.25.736):*
- **Settings:** `EncryptionSettings::from_env` reads a master key only for a
  local provider, so a KMS service ignores the key file compose names for
  everyone. `kms_key()` names the KMS key.
- **Compose:** one `x-encryption` block merged by every service that opens
  the database, in both compose projects. It carries the provider (default
  `local`), the key file, both clouds' key and previous-key variables, and
  the SDKs' credential variables as keys without values, which compose
  passes only when `.env` or the shell sets them. `make-certs.sh` makes
  `master.key` only for `local`.
- **`fcp-admin --check-kek`:** `PostgresStorage::check_key_ring` opens the
  database's ring through the environment's KEK without migrating or
  writing, and exits 0 naming the KEK and active key, or 1 naming why.
- **`restore.sh`:** a `gcp-kms:`/`aws-kms:` ring needs no `master.key`. It
  refuses an `.env` with another provider at step 3, and runs
  `--check-kek` after `pg_restore`, before `up`.
- **`fcp-backup`:**
  - `kms_kek`/`kms_ready`: a download under KMS writes no key file.
  - A whole-system restore checks first that this system's KEK is the
    snapshot's and answers a wrap and unwrap, and refuses before stopping
    anything if not.
- **The Backups page** names the KMS key (`KeyStatus.kms_key`) and says
  the restoring account must be granted on it.
- **Docs:** `docs/ENCRYPTION.md` (compose's variables and credentials, the
  move from local to KMS) and `docs/BACKUP_AND_RESTORE.md` §4.4.
- **Proved:**
  - `kms.rs` `a_restore_checks_the_key_ring_with_the_environment_s_kek`.
  - `fcp-backup/tests/backup.rs` `a_backup_under_a_kms_key_needs_no_key_file`.
  - fcp-crypto's `a_kms_provider_ignores_a_master_key_file_nobody_made`.
  - The compose stack itself on the stand-in is K3b's proof.

*K3b done (v0.25.737):*
- **`fcp_crypto::recovery`:** `RecoveryRecipient` (`FCP_RECOVERY_RECIPIENT`,
  `age1…`) and `RecoveryIdentity` (an age identity file), over the `age`
  crate.
- **The ring:** migration 183 adds `data_encryption_keys.recovery_wrapped`
  and `recovery_recipient`. `load_ring` wraps every key it unwraps whose
  recipient differs from the one set: a key made before the recipient, a
  new key after a rotate, and every key again when the recipient changes.
  `EncryptionStatus.recovery_recipient` and the Backups page's
  `KeyStatus.recovery_recipient` show it.
- **Recovery:** `encryption::recover` / `PostgresStorage::recover_key_ring`
  wrap every key under the environment's KEK from its recovery copy. No
  ring is loaded, since the old KEK cannot open it. A key never wrapped to
  the recipient, or a wrong identity, is reported unreadable and left.
  - Run as `fcp-admin --recover <identity file>` (a flag, as `--check-kek`
    is, in place of the subcommand §3.3 named).
  - It exits 1 while any key is unreadable.
- **Compose:** `FCP_RECOVERY_RECIPIENT` is in `x-encryption`, and both
  `.env` files gained a commented encryption block.
- **The Cloud KMS stand-in** binds any address (`StandInGcp::start_on`).
  `fcp-testkit`'s example `stand_in_kms` runs it as a process for the
  nightly.
- **Docs:** `docs/ENCRYPTION.md` "The recovery key", and
  `docs/BACKUP_AND_RESTORE.md` §4.4.
- **Proved:**
  - `kms.rs`
    `the_recovery_key_brings_the_secrets_back_when_the_kms_key_is_gone`: a
    key made before the recipient is wrapped at the next load, a rotated
    key at once. With the AWS key scheduled for deletion nothing starts. A
    stranger's identity opens nothing, the right one recovers both keys
    under a new local key, a second run finds them current, and both
    secrets read.
  - fcp-crypto's recovery round trip.
  - The images workflow's `stack` job gains the KMS leg (§4.4 of
    `docs/BACKUP_AND_RESTORE.md`), run on the branch's images before
    merging.

**K4 — System › Encryption.** The page of §3.3, with an e2e spec.

*K4 done (v0.25.738):*
- **The ring's rows:** `EncryptionStatus.keys` (`DataKeyInfo`: id, the KEK
  wrapping it now, created, active, whether its recovery copy is for the
  recipient set now), read from `data_encryption_keys` by
  `encryption_status`.
- **The page:** `EncryptionPage.tsx` at `/admin/encryption`, under System,
  platform administrators only (also in the command palette). It shows the
  provider, KEK, active key and recovery key (or how to set one), keys still
  under another KEK, every service's `kek` check from `/system/services`,
  the ring and the sealed columns. Rotate, Re-encrypt and Rewrap are each
  confirmed in a dialog that explains what they do, and their answers shown.
- **Proved:** `e2e/encryption.spec.ts`. The UI suite's admin now runs on a
  local master key with a recovery key (`fcp-admin/tests/ui.rs`), so every
  other spec writes its secrets sealed. A platform administrator reads the
  ring and the admin's own KEK check, cancels a rotate and then rotates
  (the new key active and recoverable at once), re-encrypts, and rewraps
  with nothing to move. A tenant administrator has no page.

**K5 — Secret references.**
- `fcp_core::secrets` in every binary's `main`, and `read_file_or_secret`
  for the file secrets.
- `parse_toml` resolving literals, and `--check-config` fetching.
- Proved with the stand-ins: a binary starts on references only, and refuses
  naming the variable when one is missing.

*K5 done (v0.25.739):*
- **`fcp_core::secrets`:** references parsed (`SecretRef`), one
  process-wide `SecretFetcher`, `resolve_environment`, `resolve_value`,
  `read_file_or_secret`, and `resolve_toml_secrets`, which `parse_toml` runs
  after `${NAME}`. A `*_FILE` variable and a `*_file` key are left to
  `read_file_or_secret`, which the master key file, fcp-push's APNs key and
  FCM account, the E911 validator's `token_file` and the link's
  `enrollment_token_file` now read through.
- **`fcp_crypto::secrets`:** `CloudSecrets` over Google's
  `google-cloud-secretmanager-v1` and `aws-sdk-secretsmanager`, inside the
  existing `gcp-kms` and `aws-kms` features. Fetches run together on a
  runtime of their own, on a thread of their own. An unavailable manager is
  retried for `SECRETS_STARTUP_WAIT` (60 s), each attempt bounded by the time
  left: Google's client retries on its own and one attempt outlasted the
  wait (54 s on a 4 s wait). A refusal fails at once. Secret Manager's
  CRC-32C is checked.
- **`startup()`** is the first line of all sixteen services' `main` (the
  `#[tokio::main]` ones renamed `run`), before their runtime. It exits 1 on
  failure, naming the variable and reference; `--check-config` therefore
  fetches too. Every service depends on fcp-crypto, and the API gateway's
  image now builds both clouds.
- **Docs:** `docs/SINGLE-NODE-SETUP.md` §4 "Secrets in a secret manager".
- **Proved:**
  - `fcp-storage-postgres/tests/secret_references.rs`, for each cloud's
    stand-in: latest, a version, the latest enabled, by name and ARN, a JSON
    key, a rotated secret, the environment with `*_FILE` left, the master key
    read from a reference, TOML literals and `${NAME}` with `*_file` left,
    bytes for a file and text required elsewhere, refusals at once naming the
    label and reference, outages waited out, a manager that never answers
    failing at the wait and not long after.
  - `fcp-admin/tests/secret_references.rs`: the admin on references only (the
    database URL from the environment, the API token as a literal, the join
    secret through `${NAME}`); `--check-config` prints no secret; the API
    takes the manager's token and not the reference's text; a missing secret
    stops the binary and `--check-config` naming the variable, and a literal
    naming its key.

**K6 — Compose and the installer.** The `secrets` service for Postgres,
`setup.sh --secrets`, `docs/KEY_MANAGEMENT_GUIDE.md` with a page per row of §4
and the IAM policies. The nightly stack runs one of its stacks on references
and KMS against the stand-ins.

*K6 done (v0.25.740):*
- **`${NAME}` in `FCP_*` variables**, expanded by `resolve_environment`
  after references are read, so a secret can be part of a longer value. The
  compose database URLs are `postgresql://fcp:$${FCP_DATABASE_PASSWORD}@…`,
  and an `x-database` block gives every database service
  `FCP_DATABASE_PASSWORD` from `.env`'s `POSTGRES_PASSWORD`.
- **The `secrets` service** (the admin image,
  `fcp-admin --secret-to-file NAME=PATH`):
  - It writes Postgres's password for `POSTGRES_PASSWORD_FILE` on a tmpfs
    volume only `postgres` mounts.
  - It writes Prometheus's four scrape tokens on another, read through
    `credentials_file`.
  - It stays up holding both, so `postgres` and `prometheus` are gated on it
    being healthy and a reboot writes them again.
  - Media, the WebRTC gateway and the API gateway now merge `*encryption`
    for the cloud credentials.
  - `FCP_GCP_SECRET_MANAGER_ENDPOINT` is passed when set.
- **The local key from a reference** (row 4):
  - `FCP_MASTER_KEY_FILE` can be set from `.env`.
  - `make-certs.sh` makes no key when it is a reference.
  - `restore.sh` checks such a key with `--check-kek`, as it does under KMS.
- **The installer:**
  - `scripts/secrets-to-manager.sh gcp|aws` runs where the CLI may create.
    It takes `.env`'s secrets, random for `change-me` and `--values` for a
    running stack, keeps existing ones, grants exactly those, and outputs
    only references.
  - D8's `up.sh --secrets gcp` gives the VM its own account with
    `cloud-platform` and ships the references. `setup.sh --secrets` applies
    them, refusing while `secrets.env` still holds a stack's secrets.
- **Docs:** `docs/KEY_MANAGEMENT_GUIDE.md`, a section per row of §4 with the
  commands and the IAM policies.
- **Proved:**
  - `fcp-admin/tests/secret_references.rs`: a URL's part from the manager,
    an unset `${NAME}` refused naming both, and `--secret-to-file` writing a
    reference's value read-only and again over its own file.
  - `fcp-testkit/tests/secrets_to_manager.rs`: the script against shim CLIs,
    showing values never on a command line or in the output, and a second
    run changing nothing.
  - The testkit reads `$$` as compose does, and `compose_stack` and
    `compose_restore` pass on the new files. Locally, `compose_stack`'s
    binaries came up and carried a call with fifteen of `.env`'s secrets
    from the Secret Manager stand-in.
  - The nightly's Cloud KMS leg now runs on references, all but the two
    tokens its checks drive the stack with
    (`stand_in_kms … <.env>`).

**K7 — D8 by hand.**
- D8 moves to Cloud KMS by the procedure in §3.3. `up.sh` gives the VM its own
  service account with the `cloud-platform` scope: the default scopes reach no
  KMS.
- D8 moves its startup secrets to Secret Manager.
- `master.key` and `secrets.env` are deleted.
- A backup is restored onto a fresh VM.

*K7 done (v0.25.741), 2026-12-04, on D8:*
- **Upgraded** to the images from main at K6's merge, after a backup.
- **Its own account:** the VM was stopped, given `fcp-d8@` with the
  `cloud-platform` scope, and started. The account holds only the KMS key
  (`encrypterDecrypter`) and, per secret, `secretAccessor`.
- **Settings across upgrades:** `setup.sh` now applies
  `/opt/d8/settings.env`, because an upgrade unpacks a fresh `.env`. It
  holds `FCP_RECOVERY_RECIPIENT`, `FCP_ENCRYPTION_PROVIDER=gcp-kms` and
  `FCP_GCP_KMS_KEY`. The proxy is now restarted after `up`: it kept the old
  services' addresses and answered 502.
- **Recovery key:** an age pair made off the box. Its public half wrapped
  the one data key at the next start (`recoverable`). The private half
  opened that wrap off the box (32 bytes).
- **To Cloud KMS:**
  - `--check-kek` was run first, then a restart with the local key as
    `FCP_PREVIOUS_MASTER_KEY_FILE`.
  - The rewrap answered 1 rewrapped, 0 unreadable.
  - Then a restart without the previous key, and a backup.
- **To Secret Manager:**
  - `secrets-to-manager.sh --values` was run from a copy of `secrets.env`.
    All 15 stored values were checked against it by hash.
  - `secrets.env` was marked `# moved` and `up.sh --secrets gcp` run
    (every secret `kept`).
  - `.env` now holds 15 references and none of the old values.
- **Restore drill:** a fresh VM with the same account restored a backup
  taken on references.
  - It had no `secrets.env`, and `master.key` was removed from the
    restored volume.
  - `restore.sh` opened the ring through KMS.
  - Postgres was made from the manager's password.
  - Every service came up healthy.
  - Users, devices and migrations matched.
- **Deleted:** `master.key` and `secrets.env`. The `certs` service makes no
  key under `gcp-kms`. A backup taken after holds none.
- **Older backups:** those taken before the move, in `/opt/d8/backups`,
  still hold the old `master.key` and their dumps under it.

## 6. Not in this project

- **Other key managers**: Azure Key Vault, HashiCorp Vault or OpenBao Transit,
  PKCS#11 HSMs. Each is one more `Kek`, and Vault Transit is the natural next
  one for an installer who wants a key manager without a cloud (Q5).
- **Encrypting media and the database files.** Recordings, voicemail and the
  database's own files are protected by disk encryption, which both clouds
  turn on by default and let you key with your own KMS key (CMEK). The guide
  says how; FCP does nothing for it.
- **Picking up a rotated startup secret without a restart.**
- **Redis.** It holds no long-lived secrets (`docs/ENCRYPTION.md`).

## 7. Questions

All twelve agreed on their recommendations (2026-12-04).

1. **Which provider is the default?** (a) `local` stays the default and the
   compose stack keeps making `master.key`; KMS is chosen by the installer;
   (b) the installer must choose. **Recommend (a).** It is what you asked for,
   and a stack must come up with no cloud account.
2. **The Rust client for Google's APIs?** (a) Google's official crates
   (`google-cloud-kms-v1`, `google-cloud-secretmanager-v1`, `google-cloud-auth`),
   as the AWS side uses AWS's SDK; (b) REST over `reqwest` with a small auth
   crate. **Recommend (a)**, checked at K1's start for maturity and size, with
   (b) as the fallback. Each service needs only two or three calls, so (b)
   stays small if (a) disappoints.
3. **Both KMS clients in every published image?** (a) Yes; (b) separate
   `-kms` images; (c) build-your-own, as now. **Recommend (a).** One image per
   binary keeps the nightly and the upgrade path simple, and the cost is size,
   which K1 measures.
4. **A recovery key?** (a) Optional, an age recipient with the private half
   kept offline; the guide urges it with KMS; (b) none, since KMS's own
   deletion delay is the safety net; (c) required with KMS. **Recommend (a).**
   A key scheduled for destruction by mistake is caught by the delay, but a
   lost account or project is not.
5. **Other key managers now?** (a) Not in this project; Vault Transit next
   if wanted; (b) add Vault Transit now; (c) add Azure now. **Recommend (a).**
6. **The reference syntax?** (a) `gcp-sm://…` and `aws-sm://…[#key]` as in
   §3.4; (b) `${sm:…}` inside the existing reference syntax. **Recommend (a).**
   It works in a plain environment variable, which (b) does not, and the
   resource name is copied as the console shows it.
7. **Where may a reference appear?** (a) Any environment variable, anything
   `${NAME}` resolves to, and TOML literals; (b) only dedicated `FCP_SECRET_*`
   variables. **Recommend (a).** Every secret FCP reads already has a
   variable or a `${}` path, and (b) would mean a second name for each.
8. **A rotated startup secret?** (a) Read at restart; (b) watched and reloaded.
   **Recommend (a).** Most of these are tokens two services share. Reloading
   one side alone breaks the pair, so a rolling restart is the right unit.
9. **File secrets?** (a) The files FCP reads itself (the master key, APNs,
   FCM) accept a reference and are read into memory; TLS stays files;
   (b) every file, TLS included, rendered to tmpfs. **Recommend (a).** TLS
   keys are made and renewed on the box, so they have no other home to name.
10. **Postgres's password in compose?** (a) The one-shot `secrets` service
    and `POSTGRES_PASSWORD_FILE` on tmpfs; (b) leave that one in `.env`.
    **Recommend (a).** Otherwise "nothing secret on the box" has an exception
    that is the most valuable secret on it.
11. **A key manager unreachable at startup?** (a) Retry 60 seconds, then exit
    naming what failed; (b) exit at once; (c) start without secrets.
    **Recommend (a).** A VM boots faster than its metadata route at times,
    and (c) fails open.
12. **Choosing the provider in the UI?** (a) No; the page shows it, and it is
    set in the environment; (b) set on the page and stored. **Recommend (a).**
    The provider must be known before the database can be read, so storing it
    there is circular.
