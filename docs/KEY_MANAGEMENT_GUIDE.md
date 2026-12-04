# Keys and secrets: the installer's guide

Where a deployment's keys and secrets live is chosen once, when it is
installed, and can be changed later. This guide covers the four choices in
`docs/KEY_MANAGEMENT.md` §4, one section each, with the commands and the
IAM policies for each. The design and its reasons are in that document. How
the encryption works is in `docs/ENCRYPTION.md`, and backups are in
`docs/BACKUP_AND_RESTORE.md`.

Two kinds of secret are involved:

- **The admin's secrets**: trunk passwords, provider credentials, SSO client
  secrets and the like. They are always sealed in Postgres, under data keys
  wrapped by the *master key* (the KEK). What changes between the rows below
  is where that master key lives.
- **Startup secrets**: what a service needs before it can open anything,
  namely Postgres's password and the tokens the services use with each
  other. They are in `.env`, or in a secret manager that `.env` names.

| | Master key | Startup secrets | On the box |
|---|---|---|---|
| [1. Local](#1-local) (the default) | `master.key` in the certs volume | `.env` | `master.key`, `.env` |
| [2. KMS](#2-kms) | Cloud KMS or AWS KMS | `.env` | `.env` |
| [3. KMS + secret manager](#3-kms--secret-manager) | Cloud KMS or AWS KMS | references in `.env` | nothing secret on a cloud VM |
| [4. Local + secret manager](#4-local--secret-manager) | in the secret manager | references in `.env` | nothing secret but the cloud credential |

Every row is supported, and each is run by CI:

- **Rows 1 and 2:** the stack tests and the nightly's Cloud KMS leg.
- **Row 3:** that same nightly leg, run on references.
- **Row 4:** `fcp-storage-postgres/tests/secret_references.rs`.

A site (`docs/SITE_SETUP.md`) chooses its own row: its compose project
takes the same variables.

**With any row, set a recovery key.** It is an age key pair, and its private
half is kept off the box. Every data key is also wrapped to it, so it is the
way back if the master key is lost (`docs/ENCRYPTION.md`, "The recovery
key"):

```bash
age-keygen -o fcp-recovery.key      # keep this file offline; it prints the public key
FCP_RECOVERY_RECIPIENT=age1…        # in .env
```

On D8, settings like this one go in `/opt/d8/settings.env` instead, which
`setup.sh` puts into `.env` on every run: an upgrade unpacks a fresh `.env`.

## 1. Local

This is what the compose stack does out of the box. The `certs` service
makes a random `master.key` in the `fcp-certs` volume on first start, and
every service reads it. `.env` holds Postgres's password and the tokens.

- **Protect** `.env` (mode 600; D8's `setup.sh` makes it so) and the volume.
  Anyone who has both of them, or a backup and its key, can read every
  sealed secret.
- **Back up** the key apart from the data. A backup made by `backup.sh` or
  `fcp-backup` holds the database, and the key is needed to read it. Download
  the key once from System › Backups (an age file under a passphrase) and
  keep it offline (`docs/BACKUP_AND_RESTORE.md`).
- **Nothing to grant**: nothing leaves the box.

## 2. KMS

The master key is a key in Cloud KMS or AWS KMS and never leaves it. The
services ask KMS to wrap and unwrap the data keys, using the machine's own
account. No `master.key` is made. Startup secrets stay in `.env`.

### Google Cloud

```bash
gcloud kms keyrings create fcp --location us-central1
gcloud kms keys create kek --keyring fcp --location us-central1 --purpose encryption
gcloud kms keys add-iam-policy-binding kek --keyring fcp --location us-central1 \
    --member serviceAccount:<the VM's account> \
    --role roles/cloudkms.cryptoKeyEncrypterDecrypter
```

The VM must run as that service account **with the `cloud-platform`
scope**. With the default scopes, KMS refuses for "insufficient
authentication scopes". Changing a VM's account or scopes needs it stopped:

```bash
gcloud compute instances stop <vm>
gcloud compute instances set-service-account <vm> \
    --service-account <the VM's account> --scopes cloud-platform
gcloud compute instances start <vm>
```

Then, in `.env`:

```bash
FCP_ENCRYPTION_PROVIDER=gcp-kms
FCP_GCP_KMS_KEY=projects/<project>/locations/us-central1/keyRings/fcp/cryptoKeys/kek
```

### AWS

Create a symmetric key (`aws kms create-key`, and an alias if you like).
The instance's role gets this policy, and nothing more is needed for KMS:

```json
{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Action": ["kms:GenerateDataKey", "kms:Decrypt", "kms:Encrypt"],
    "Resource": "arn:aws:kms:<region>:<account>:key/<key id>"
  }]
}
```

```bash
FCP_ENCRYPTION_PROVIDER=aws-kms
FCP_AWS_KMS_KEY_ID=arn:aws:kms:<region>:<account>:key/<key id>
AWS_REGION=<region>
```

### Off a cloud VM

Off a cloud VM there is no machine account, so a credential is needed:

- **Google:** put a service account key file in the `fcp-certs` volume and
  set `GOOGLE_APPLICATION_CREDENTIALS=/var/lib/fcp/certs/<file>.json`.
- **AWS:** set `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`.

That credential is then the secret on the box.

### Moving a running stack from local to KMS

Follow `docs/ENCRYPTION.md` ("Moving a compose stack from local to KMS"):

1. Name the old key as `FCP_PREVIOUS_MASTER_KEY_FILE`.
2. Rewrap from System › Encryption, or with
   `POST /api/v1/system/encryption/rewrap`.
3. Take a backup.
4. Delete `master.key`.

### Check

- System › Encryption shows the provider and the KMS key.
- Every service's `kek` check is green on System › Services.
- `docker compose run --rm --no-deps fcp-admin /app/fcp-admin --check-kek`
  opens the key ring and changes nothing.

## 3. KMS + secret manager

This is row 2 with the startup secrets moved out of `.env` as well. Each
one is a secret in Google Secret Manager or AWS Secrets Manager. `.env`
holds only references to them:

```bash
POSTGRES_PASSWORD=gcp-sm://projects/<project>/secrets/fcp-postgres-password
FCP_EVENTS_AUTH_TOKEN=gcp-sm://projects/<project>/secrets/fcp-events-auth-token
# or aws-sm://fcp/postgres-password, …
```

Each service reads its references once, before anything else, with the
machine's account, and logs `secrets: read <variables> from a secret
manager`. Postgres's own image cannot read a reference. For it, the
`secrets` service writes the password onto a tmpfs volume that only
`postgres` mounts. It writes the tokens Prometheus scrapes with onto
another such volume.

### Making the secrets

`deploy/docker-compose/scripts/secrets-to-manager.sh` does this. Run it
where the manager's command line may create secrets and grant access to
them, which is your own machine and not the VM. The VM only ever reads them.

```bash
cd deploy/docker-compose
scripts/secrets-to-manager.sh gcp --project <project> \
    --grant <the VM's account> --out secrets.refs
# or
scripts/secrets-to-manager.sh aws --role <the instance's role> --region <region> \
    --out secrets.refs
```

What the script does:

- **Which secrets:** Postgres's password and every `*_TOKEN`, `*_TOKENS` and
  `*_SECRET` in `.env`. A value that says `change-me` becomes a new random
  one. Any other value is kept as it is.
- **Created** in the manager as `fcp-<name>` (Google) or `fcp/<name>`
  (AWS). A secret that already exists is kept, so running the script again
  changes nothing.
- **Granted:** the VM's account gets `roles/secretmanager.secretAccessor` on
  exactly those secrets. On AWS, one inline policy, `fcp-startup-secrets`,
  is put on the role (below).
- **Output:** `secrets.refs` holds the reference lines, and no values. Every
  value goes from `openssl` to the CLI through a pipe and is never written
  to a file or put on a command line.

Apply `secrets.refs` to the stack's `.env`, replacing each line it names,
and bring the stack up. D8 does all of this in one step:

```bash
bash deploy/gcp-d8/up.sh --secrets gcp <domain> [email]
```

That command does the following:

1. Gives the VM its own service account with the `cloud-platform` scope.
2. Runs the script against that account.
3. Ships only `secrets.refs` to the VM.
4. Runs `setup.sh --secrets gcp`, which puts the references into `.env` in
   place of `secrets.env`.

For KMS, grant the same account on the key as in row 2.

### The AWS policy, whole

KMS and the startup secrets for an instance role:

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": ["kms:GenerateDataKey", "kms:Decrypt", "kms:Encrypt"],
      "Resource": "arn:aws:kms:<region>:<account>:key/<key id>"
    },
    {
      "Effect": "Allow",
      "Action": "secretsmanager:GetSecretValue",
      "Resource": ["arn:aws:secretsmanager:<region>:<account>:secret:fcp/*"]
    }
  ]
}
```

The script's own policy names each secret's ARN instead of `fcp/*`. A
secret encrypted with a customer-managed key, rather than
`aws/secretsmanager`, also needs `kms:Decrypt` on that key.

### Moving a running stack

Postgres keeps the password it was created with. So a running stack moves
with **its own values**, never fresh ones:

1. Copy the old `secrets.env` (D8's, or your `.env`) to the machine you run
   the script from. Run the script with `--values <that file>`.
2. Apply `secrets.refs` and run `docker compose up -d`.
3. Check that every service is healthy.
4. Delete the copy and the box's `secrets.env`. D8's `setup.sh --secrets`
   refuses while `secrets.env` is still there, unless its first line reads
   `# moved`.

### Reading a token

`.env` no longer holds the tokens. The admin's token can be read where the
stack runs:

```bash
docker exec fcp-secrets cat /run/fcp-scrape/admin
```

Anywhere else, read it from the manager:
`gcloud secrets versions access latest --secret fcp-admin-auth-token`.

### A changed secret

The manager is read at startup. After you add a new version, restart the
services that take it. For Postgres's password, change it in Postgres first
(`ALTER USER fcp PASSWORD …`), then add the version, then run
`docker compose up -d --force-recreate`.

### A managed database

With Cloud SQL or RDS, the services' database URLs take the password
reference directly, and the `secrets` and `postgres` services are not used.

## 4. Local + secret manager

The master key is a local key, but it is held by the secret manager rather
than the certs volume. This suits an installer who wants the box to hold
nothing secret without paying KMS for each unwrap. The secret manager is
read once at startup and KMS is never called.

```bash
openssl rand -base64 32 | gcloud secrets create fcp-master-key --data-file=-
gcloud secrets add-iam-policy-binding fcp-master-key \
    --member serviceAccount:<the VM's account> --role roles/secretmanager.secretAccessor
```

```bash
FCP_ENCRYPTION_PROVIDER=local
FCP_MASTER_KEY_FILE=gcp-sm://projects/<project>/secrets/fcp-master-key
# or aws-sm://fcp/master-key
```

How the compose files and scripts handle it:

- `FCP_MASTER_KEY_FILE` may name a reference, and every service reads the
  key through it.
- The `certs` service makes no `master.key` (it logs "the master key is
  gcp-sm://…; none is made").
- `restore.sh` does not look for the key in the backup. Once the database is
  back, it checks this host's access to the key, as it does under KMS.

Move the startup secrets as in row 3.

**Moving an existing local key**: the key keeps its value, so the key ring
needs nothing rewrapped.

1. Put `master.key`'s content in the manager:

   ```bash
   docker run --rm -v <project>_fcp-certs:/c:ro alpine cat /c/master.key \
       | gcloud secrets create fcp-master-key --data-file=-
   ```

2. Set `FCP_MASTER_KEY_FILE` and run `docker compose up -d`.
3. Check that the services are healthy.
4. Delete `master.key` from the volume:

   ```bash
   docker run --rm -v <project>_fcp-certs:/c alpine rm /c/master.key
   ```

## Faults

| What you see | Why |
|---|---|
| A service exits with `secrets: X is gcp-sm://…, which could not be read: … PermissionDenied` | The account has no accessor role on that secret, or the VM lacks the `cloud-platform` scope |
| `… NotFound` / `ResourceNotFoundException` | The reference names a secret that is not there |
| `… was built without Google Cloud support` | A binary built from source without `fcp-crypto/gcp-kms` (or `aws-kms`). The published images have both |
| `postgres` waits on `secrets` | The `secrets` service could not read `POSTGRES_PASSWORD`. Check `docker logs fcp-secrets` |
| A service waits 60 s at startup, logging retries | The manager or KMS is not answering. It exits naming the reference if that lasts |
| `X refers to ${FCP_…}, which is not set` | A value with `${NAME}` (the database URLs) where `NAME` is missing from the environment |

`--check-config` on any binary reads every reference, and it finds all of
these before a deploy.
