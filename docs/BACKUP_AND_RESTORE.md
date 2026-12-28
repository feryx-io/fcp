# Backup, restore and upgrade

Scheduled, off-box backups run from the admin are designed in
`docs/SCHEDULED_BACKUPS.md`.

How a deployment is kept: where every piece of state lives, what a
backup must hold, what a restore needs, and what an upgrade does. The
design behind it, with what the survey found, is
`docs/BACKUP_RESTORE_UPGRADE.md`; this is the document an operator
reads.

## 1. Where the state is

Every binary keeps its state in one of four places.

| Where | What | Re-derivable? |
|---|---|---|
| **Postgres** (one database, `fcp` in the compose stack) | Every configuration object — tenants, users, devices, trunks, numbers, routing rules, flows, meetings, rate plans; registrations (unless the registrar's `registration_backend` is `redis`); the CDR tables, partitions and rollups; the rows for call recordings, conference recordings and voicemail messages, each naming the node that holds the file and its path; legal holds, the deletion log, subject requests, the audit log; the billing ledgers; the key ring — every data encryption key, wrapped by the master key | **No.** This is the platform. |
| **The master key** (`master.key` in the compose stack's `fcp-certs` volume; `FCP_MASTER_KEY` or `FCP_MASTER_KEY_FILE` from source; or a key in Cloud KMS or AWS KMS, §4.4) | The key every data encryption key is wrapped with | **No.** Without it every sealed column — SIP passwords, trunk passwords, PINs, webhook secrets — is unreadable, and a different key against the same database refuses to start naming the mismatch (`docs/ENCRYPTION.md`). The CA and the service certificates beside it in the volume are re-derivable: `make-certs.sh` remakes what is missing under a kept CA, and a new CA only means phones and browsers trust it again. |
| **Files on a node** | Call recordings, conference recordings, voicemail messages and greetings, subject-export archives — the files whose rows are in Postgres; prompts and announcements; the CDR spool (records hung up and not yet shipped to the stream); the TTS cache | Recordings, voicemail and exports, **no**: a row whose file is gone is a recording nobody can play. Prompts and announcements are what was uploaded. The spool empties itself. The TTS cache is a cache. |
| **Redis** | Cluster membership and each node's heartbeat; registrations when the Redis backend is on; the event stream and its consumers' positions; the CDR stream `fcp:cdrs`; the job queue — webhook deliveries, recording processing, cleanup; call parking; the registration cache | Membership, caches and positions, **yes**. Registrations re-register on the phone's next refresh. The CDR stream re-ships from each node's spool, and the processor writes `ON CONFLICT DO NOTHING`, so a record shipped twice is stored once. The job queue's pending entries, **no**: a webhook retry or a cleanup queued and not yet run is lost with Redis, and the next event redoes it. |

Two consequences. **The database and the master key are one unit**: a
dump without the key holds secrets nobody can open; a key without the
dump is a key to nothing. Back them up together and restore them
together. **A recording's row names a path on a node**, so a restore
puts each node's files back at the paths its rows name — in the compose
stack, the same volume at the same mount; from source, the same
directory on the same node.

## 2. The directories, per binary

What each binary writes to disk, the key that names the directory, and
the default when the key is unset. The compose stack's configurations
set every one under a volume; a deployment from source sets them to
wherever it backs up.

| Binary | Key | Default | Compose stack |
|---|---|---|---|
| `fcp-call-manager` | `[media] recording_dir` | `./recordings` (the working directory) | `/app/data/recordings` (`call-manager-data`) |
| | `[media] prompts_dir` (system prompts spoken at startup, re-derivable, and the built-in `hold-music.wav`, likewise) | `/tmp/fcp/audio/prompts` | `/app/data/prompts` (`prompts`, shared with the admin) |
| | `[media] tts_cache_dir` | `/tmp/fcp/tts_cache` | `/app/data/tts-cache` |
| | `[cdr] spool_dir` | — | `/app/data/cdr-spool` |
| `fcp-conference` | `[conference] recordings_dir` | `/var/fcp/conference/recordings` | the same (`conference-recordings`) |
| | `[conference] announcements_dir` | `/var/fcp/conference/announcements` | mounted from `configs/announcements`, read-only |
| | `[cdr] spool_dir` | — | `/var/lib/fcp/cdr-spool` (`conference-cdr-spool`) |
| `fcp-media` | `[recording] base_dir` | `/var/lib/fcp/media/recordings` | the same (`media-recordings`) |
| | `[recording] prompts_dir` | `/var/lib/fcp/media/prompts` | the same (`media-prompts`) |
| `fcp-voicemail` | `[voicemail] recordings_dir`, `greetings_dir` | `/var/fcp/voicemail/…` | `/var/lib/fcp/voicemail/…` (`voicemail-data`) |
| `fcp-admin` | `[compliance] exports_dir` | `/var/lib/fcp/exports` | `/app/data/exports` (`admin-data`) |
| | `prompts_dir` | `/tmp/fcp/audio/prompts` | `/app/data/prompts` (`prompts`): prompts uploaded and spoken here, not re-derivable. A prompt's row names its file by path, and every node that plays it (call manager, IVR, voicemail, conference) opens that path, so the volume is mounted at the same path in each |
| | `profile_pictures_dir` | `/tmp/fcp/profile-pictures` | `/app/data/profile-pictures` (`admin-data`) |
| | `[api.firmware] directory` | unset (no uploads) | `/app/data/firmware` (`admin-data`): uploaded firmware images, re-derivable by uploading them again, but the rows in `firmware_images` name them |
| | `[api.captures] directory` | unset (no captures) | `/app/data/captures` (`admin-data`): captures apps uploaded (`docs/CALL_DIAGNOSTICS.md` §3), not re-derivable; the rows in `device_captures` name them, and a file restored without its row is never served or removed |
| `fcp-tts` | `[tts] cache_dir` | `/tmp/fcp/tts_cache` | `/var/lib/fcp/tts_cache` (`tts-cache`; a cache) |
| every binary that opens Postgres | `FCP_MASTER_KEY_FILE` | unset (encryption off) | `/var/lib/fcp/certs/master.key` (`fcp-certs`) |

The IVR, presence, SBC, registrar, events, gateway, WebRTC and jobs
binaries write nothing to disk that a backup needs: their state is in
Postgres and Redis. (The jobs worker's CDR archive, when `[cdr_archive]`
is set, is a bucket or a directory of its own, versioned there.)

## 3. What a backup holds

A backup is: a dump of the database; the master key (and, to spare
phones a new CA, the CA beside it); every directory in §2 marked as
not re-derivable, from every node; and a manifest saying which release
took it. Redis is not in it, and §1 says what that costs. Point-in-time
recovery and streaming replicas are the Postgres documentation's
subject, not this one's.

### 3.1 The compose stack: `backup.sh`

```bash
cd deploy/docker-compose
scripts/backup.sh /backups/fcp-$(date +%F)
```

The directory must be new or empty. `postgres` must be running; the
rest of the stack may be up or stopped. The script needs `docker` and
`sha256sum` on the host and nothing else — `pg_dump` runs inside the
`postgres` container, so the client is always the server's own — and
it prints every step. It writes:

| File | What |
|---|---|
| `fcp.dump` | `pg_dump -Fc --no-owner --no-privileges` of the `fcp` database: one consistent snapshot of every table in §1, the key ring included |
| `fcp-certs.tar.gz` | the master key, the CA and every service certificate |
| `call-manager-data.tar.gz`, `admin-data.tar.gz`, `voicemail-data.tar.gz`, `conference-recordings.tar.gz`, `conference-cdr-spool.tar.gz`, `media-recordings.tar.gz`, `media-prompts.tar.gz`, `prompts.tar.gz` | each stateful volume of §2, a tar of its root with ownership kept; a volume that does not exist because its service never ran is skipped and named under `volumes_absent` |
| `manifest` | `taken_at`, `stack_version` (the admin image's binary asked `--version`, or the checkout's when no image is built), `project`, `kek_id` (the key ring's active KEK — what `master.key` must fingerprint to), `volumes`, `volumes_absent` |
| `SHA256SUMS` | every file's checksum; `sha256sum -c SHA256SUMS` verifies a copy |

Not in it: `postgres-data` (that is the dump), `tts-cache` and
`redis-data` (re-derivable, §1), `sbc-data`, `presence-data`,
`registrar-data`, `conference-data`, `ivr-data`, `voicemail-settings`,
`media-data`, `webrtc-gw-data`, `gateway-data`, `events-data`, `jobs-data`,
`tts-data`, the site's `link-settings` and both projects' `admin-settings`
(each node's last-known-good settings, delivered again by the admin, the
admin's read again from the database it keeps them in, and holding
secrets opened; `docs/CONFIGURATION_IN_DATABASE.md` C6–C8; fcp-backup keeps its own in `backup-data`, which is not in the
backup either),
`prometheus-data` and `grafana-data`
(the monitoring stack's own). The script refuses to finish without
`fcp-certs`: a dump without the key is secrets nobody can open.

**The dump is a snapshot; the volumes are copied after it, live.** A
recording still being written when its volume is copied is partial in
the backup, and a file finished after the dump has no row — both are
harmless to a restore and both are the price of not stopping. For a
backup with neither, stop the services that write files first and
leave the database up:

```bash
docker compose stop fcp-call-manager fcp-conference fcp-media fcp-voicemail fcp-admin
scripts/backup.sh /backups/fcp-$(date +%F)
docker compose start fcp-call-manager fcp-conference fcp-media fcp-voicemail fcp-admin
```

Keep the backup somewhere that is not the host: the directory is what
`restore.sh` (§4) takes, whole. Take one before every upgrade (§5).

### 3.2 From source: the same commands

A deployment from source runs the same four steps against its own
paths — the database URL each binary's `[storage] database_url` names,
the key file `FCP_MASTER_KEY_FILE` names, and the directories §2
lists as set on each node. On the node that holds the key and reaches
the database:

```bash
OUT=/backups/fcp-$(date +%F); mkdir -p "$OUT"
pg_dump -Fc --no-owner --no-privileges "$DATABASE_URL" > "$OUT/fcp.dump"
cp "$FCP_MASTER_KEY_FILE" "$OUT/master.key"; chmod 600 "$OUT/master.key"
psql -tA -c "SELECT kek_id FROM data_encryption_keys WHERE active" "$DATABASE_URL" > "$OUT/kek_id"
```

On every node, each directory of §2 that is not re-derivable — the
call manager's `recording_dir`, `prompts_dir` and `spool_dir`, the
conference server's `recordings_dir` and `spool_dir`, the media
server's `base_dir` and `prompts_dir`, the voicemail server's two, the
admin's `exports_dir` — as a tar, named for the node and the key:

```bash
tar -C /var/lib/fcp/media/recordings -czf "$OUT/node-2.media-recordings.tar.gz" .
```

Then the checksums beside them (`cd "$OUT" && sha256sum * > SHA256SUMS`),
and a note of the release (`fcp-admin --version`). The `pg_dump` and
`psql` on the node must be the server's major version or newer. A
restore is §4 with the same files: the key on every node first, the
dump into an empty database, each tar back at the path its node's
rows name.

## 4. What a restore needs

A fresh stack — or a stack whose data is gone — with the key restored
before any service starts, the database restored before any service
opens it, and each node's files at the paths its rows name. The first
service to start finds a key ring wrapped by the key it holds; a wrong
key refuses to start, naming the KEK the ring wanted and the one it
was given. Everything the deployment did after the backup is gone,
including erasures: a restored backup can hold what a subject request
removed since, which is why `docs/COMPLIANCE_FOLLOWUPS.md` §9 counts
backups as a store erasure does not reach and the report says so.
Redis starts empty, and §1 says what that means. A deployment whose
master key is in Cloud KMS or AWS KMS restores the same way without a
key file, and §4.4 says what changes.

### 4.1 The compose stack: `restore.sh`

```bash
cd deploy/docker-compose
docker compose down -v                  # drops what is there, if anything
scripts/restore.sh /backups/fcp-2026-09-24
```

The directory is one `backup.sh` wrote. The script refuses at the first
thing wrong and touches nothing before it is sure, in this order:

1. **The manifest and the checksums.** `sha256sum -c SHA256SUMS`; a
   copy that does not match is refused as damaged.
2. **A fresh stack.** No volume of the stack may exist. A restore never
   merges into a running deployment; `docker compose down -v` is the
   operator's step, and it drops everything.
3. **The key is the key.** `master.key` inside `fcp-certs.tar.gz` must
   fingerprint to the KEK id the manifest's key ring names (`local:` and
   the first eight bytes of its SHA-256, as every binary derives it). A
   key and a dump not taken together are refused here, before any
   service could refuse them.
4. **The volumes**, each created as compose names and labels it and
   filled from its tar, the certs volume first.
5. **The database.** `postgres` is started alone and waited for; the
   dump is restored into its empty `fcp` database with `pg_restore
   --no-owner --no-privileges --exit-on-error`; the key ring it holds
   must name the manifest's KEK id.
6. **Up.** `docker compose up -d --build`, unless `--no-up`.

After it, every service starts under the restored key, the users
register with their sealed passwords, and the recordings are where
their rows say. The service certificates in the volume name the
address the backup's host had (`HOST_IP`); on a host with another
address, remove them from the volume after the restore and before
`up` — not `ca.*` and not `master.key` — and the `certs` service
remakes them under the kept CA, so phones that trust it keep
trusting it.

### 4.2 From source: the same commands

The key file first, on every node, at the path `FCP_MASTER_KEY_FILE`
names; then the dump into an empty database — `createdb fcp` or its
equivalent, then `pg_restore --no-owner --no-privileges --exit-on-error
-d "$DATABASE_URL" fcp.dump` — before any binary opens it; then each
tar back at the directory its node's configuration names (`tar -C
/var/lib/fcp/media/recordings -xzf node-2.media-recordings.tar.gz`);
then the binaries. Check the key before starting anything:

```bash
echo "local:$(tr -d '[:space:]' < master.key | base64 -d | sha256sum | cut -c1-16)"
psql -tA -c "SELECT kek_id FROM data_encryption_keys WHERE active" "$DATABASE_URL"
```

The two must be equal. A binary started with another key exits at once
with `active data encryption key … was wrapped by KEK local:… but this
process is configured with KEK local:…`.

### 4.3 Proved

`crates/fcp-call-manager/tests/compose_restore.rs` runs these commands
against the binaries' own directories: the stack's database services
start from the compose configurations with encryption on, a user made
through the admin API (so their SIP credentials are sealed) registers
and calls a room; the dump, the tars, the manifest and the checksums
are taken; the database is dropped and the directories deleted; the
backup is restored into a new database and directory. With a different
master key beside the restored certificates, every one of the nine
services that opens the database refuses to start, naming both KEKs.
With the right one, the same data encryption key is active, the old
user registers with the sealed password and the room takes a call.

### 4.4 Under Cloud KMS or AWS KMS

When `FCP_ENCRYPTION_PROVIDER` is `gcp-kms` or `aws-kms`
(`docs/ENCRYPTION.md`), the key that wraps the key ring never leaves the
key manager, and nothing on the box can open the secrets alone:

- **A backup holds no key.** The `certs` service makes no `master.key`,
  and `fcp-certs.tar.gz` holds the CA and the certificates only. The
  manifest's `kek_id` names the KMS key (`gcp-kms:projects/…/cryptoKeys/…`
  or `aws-kms:<key>`). The scheduled backups' snapshots carry it as their
  `kek:` tag, and the Backups page names the key in place of the
  download.
- **A restore needs the key and an account allowed to use it.** This
  stack's `.env` must name the same provider and key as the backup's.
  The host's account (a GCE VM's service account, an EC2 instance's role,
  or the credentials in `.env`) must be granted on the key, as in
  `docs/ENCRYPTION.md`. A restore into another project or account means
  granting that account on the original key first.
- **`restore.sh`** checks this where it checked the key's fingerprint.
  At step 3 it refuses a stack whose `.env` sets another provider. At
  step 5, once the database is restored, it runs
  `docker compose run --rm --no-deps fcp-admin /app/fcp-admin --check-kek`,
  which opens the restored key ring through the key as a starting node
  would and writes nothing. A refusal stops the script before `up`,
  printing the key manager's words (`PERMISSION_DENIED`,
  `AccessDeniedException`, a disabled key) and the command to run again
  once the grant is in place.
- **`fcp-backup`** builds a download without asking for a key. A
  whole-system restore checks that this system's KEK is the snapshot's
  and answers a wrap and an unwrap now, and stops nothing until it does.
- **Losing the key loses every secret.** The ways are a destroyed key
  version (Cloud KMS keeps one 30 days by default, AWS 7 to 30), a closed
  account, or a lost project. The recovery key (`FCP_RECOVERY_RECIPIENT`,
  `docs/ENCRYPTION.md`, "The recovery key") is the way back that does not
  depend on the key manager. A backup carries each key's recovery copy in
  its dump, so a restore followed by `fcp-admin --recover` opens it under
  a new key.

The nightly's `stack` job runs the compose stack under the Cloud KMS
stand-in with a recovery key:
- a call through the stack;
- a backup holding no key file, dropped and restored through
  `--check-kek`, then a call;
- the key manager killed, the ring recovered under a new local key with
  `--recover`, then a call on the old secrets.

Also proved by `fcp-storage-postgres/tests/kms.rs`
`a_restore_checks_the_key_ring_with_the_environment_s_kek` (the check
answers, refuses a revoked grant at once naming the key, and refuses a
wrong local key) and `fcp-backup/tests/backup.rs`
`a_backup_under_a_kms_key_needs_no_key_file` (a backup under the AWS
stand-in, downloaded without a key, a whole-system restore refused while
the grant is revoked and done once it is back).

## 5. What an upgrade does

Every binary that opens Postgres runs the schema migrations at
startup. The first node of a new release migrates the schema for all;
a node of the previous release keeps running against it, but a binary
older than the schema **refuses to start** — so once one new node has
started, the way back is not the old binary but the backup taken before
the upgrade. Take one.

### 5.1 The rules

1. **Back up first** (§3). A restore (§4) is the only rollback.
2. **The first new node migrates the schema** for every node. It runs
   the migrations it carries that the database has not, in order, at
   startup, before it serves.
3. **An old binary against a new schema refuses to start.** The
   database has applied a migration the binary does not carry
   (`VersionMissing` in its log). Restarting the old release on any
   node is not a rollback; restoring the backup is.
4. **A migration is never edited after it ships.** Every node checks
   each applied migration's checksum at startup and refuses on a
   mismatch (`VersionMismatch`). A mistake is fixed by the next
   migration.
5. **A migration may add, but not take away what the previous release
   reads.** Old and new nodes share one schema while an upgrade runs.
   A table, view or column may be created; a column made nullable or
   given a default; an index or constraint dropped. A table, view or
   column may not be dropped or renamed, and a column's type may not
   change, until no node of the previous release is left — which is the
   release after. Such a *contraction* ships one release after the code
   stopped reading what it removes, and says so on a line of its own:

   ```sql
   -- fcp: contraction: cdrs.cost_cents, read by nothing since v0.25.261
   ALTER TABLE cdrs DROP COLUMN cost_cents;
   ```

   CI refuses a new migration that contracts without that line
   (`scripts/check-migrations.sh`, on every migration above 077; the
   three older ones that contract predate the rule).
6. **One release at a time.** A rolling upgrade goes from the previous
   release to the next; skipping one means a migration written for a
   schema the running nodes never had.

### 5.2 What the cluster shows

Every node's heartbeat carries its version, and every node groups the
members by it at each discovery:

- **`/status`** on the call manager and the conference server:
  `cluster_versions` — `versions` (release → node ids), `skew` (more
  than one release), `summary`.
- **`/metrics`**: `fcp_cluster_version_skew` (1 while more than one
  release runs) and `fcp_cluster_nodes_by_version{version=…}`.
- **The admin API**: `GET /api/v1/cluster/nodes` has each node's
  `version`; `GET /api/v1/cluster/stats` has `versions` and
  `version_skew`.
- **The admin UI's cluster page**: the version column, and a banner
  naming who is on what while the releases differ.
- **`system.version_skew`**, when the set of releases changes while
  there is or was more than one: the first new node starting, the last
  old one stopping, with `versions`, `skew` and `summary`. Said by
  every node that sees it, never acted on — a rolling upgrade is a skew
  on purpose. A skew that stays is an upgrade that stopped half way.

### 5.3 The compose stack

```bash
cd deploy/docker-compose
scripts/backup.sh /backups/fcp-$(date +%F)      # §3
git pull                                        # the release to run
docker compose config --quiet                   # the compose file still resolves
docker compose up -d --build                    # rebuilds what changed, restarts it
docker compose ps                               # every service up
scripts/check-configs.sh                        # the proxy and Prometheus run this release's files
```

The proxy's nginx configuration and Prometheus's are written from the
compose file. Compose recreates a container when its definition changes,
not when only such a file's content does, so each file is also a label
on its service (`io.feryx.fcp.config`) and a changed file recreates it.
Before v0.25.895 there was no label, and an upgrade left both on the
files of the first install. The first upgrade to v0.25.895 or later
recreates them; `scripts/check-configs.sh` says if a container's file is
not the compose file's.

Every service restarts as its image changes; the first to open the
database migrates it, the rest wait on `depends_on` and find it done.
Calls in progress on the call manager end with the restart — the compose
stack is one node, with nowhere to drain to. To see it went well:
`docker compose logs --since 5m | grep -i migrat`, then the admin UI's
cluster page or `/status` on the call manager showing the new version.

**If it does not come up**: a service that exits at once prints the
rule it broke (`docker compose logs <service>`); a `VersionMissing`
means an old image met the new schema — `docker compose build` that
service again; anything else, `docker compose down` (not `-v`),
`git checkout` the previous release, `docker compose down -v`, restore
the backup (§4), `up -d --build`.

### 5.4 A cluster

One node at a time, the runbook's drain first
(`docs/CLUSTER_OPERATIONS_RUNBOOK.md` §5): back up, then on each node in
turn — drain, wait for its calls to end, stop, install the release,
start, wait for `/ready` to answer 200 and the node to show the new
version on the cluster page — and only then the next. The first node
started migrates the schema; from then on `system.version_skew` says
the cluster runs two releases, and says again when it runs one. The
order of nodes does not matter to the schema; upgrade the binaries
that share a database in one pass rather than leaving some behind.

What cannot be rolled forward is rolled back whole: stop the new
nodes, restore the backup (§4) — the database, the key, every node's
files — and start the previous release. A new node's calls and
recordings since the backup are lost with it; the CDR spool on each
node re-ships what it holds.

### 5.4.1 Behaviour an upgrade changes

Changes that need something of a configuration the operator keeps:

- **v0.25.397: `[registrar] auth_invites` is on by default**
  (`docs/EDGE_SECURITY.md` §2.1). A call manager with `auth_enabled`
  challenges every INVITE except a carrier's on an enabled trunk and a
  peer's in `[e911] trusted_edges`, loopback included. Before upgrading,
  list in `trusted_edges` every binary that INVITEs the call manager
  without a user's password: the SBC in front of it, the WebRTC gateway,
  and the conference, voicemail and IVR servers. The shipped compose and
  single-node configurations trust `127.0.0.0/8`, since everything there
  runs on one host. Phones answer the challenge with the credentials they
  register with. Setting `auth_invites = false` keeps the old behaviour,
  and is warned about at every start.
- **v0.25.512: a digest must be signed for the Request-URI**
  (`docs/EDGE_SECURITY.md` §2.7, #307). A REGISTER, INVITE or SUBSCRIBE
  whose digest `uri` is not the Request-URI, as RFC 3261 §19.1.4 compares
  them, is answered `400 Bad Request`. Real phones sign the Request-URI;
  SIPp, and anything on the way that rewrites the Request-URI after the
  phone signed it, do not. Before upgrading, look in a v0.25.511 call
  manager's log for "A digest signed for another Request-URI": a device
  named there is refused after the upgrade. `digest_uri_check = false`
  (`[registrar]` on the call manager and the standalone registrar, `[sip]`
  on the presence server) logs and accepts it as before.
- **v0.25.525: REGISTERs per source are limited by default**
  (`docs/CAPACITY_AND_SURVIVABILITY.md` §10, #314). A call manager or
  registrar whose `[admission]` does not set `max_register_cps_per_source`
  refuses a source's REGISTERs past 50 a second with `503` and
  `Retry-After` (a challenged registration is two). Peers in
  `[sip] trusted_sources` or `[e911] trusted_edges`, trunks and cluster
  members are exempt. Before upgrading, make sure every SBC, load balancer
  or site link that registers devices on their behalf is in one of those
  lists; otherwise all its devices share its 50. `max_register_cps_per_source
  = 0` keeps the old behaviour.
- **v0.25.526: an events server's stream consumer is its node id**
  (#341). `[event_bus] consumer_name` is read from the file only and is no
  longer stored with the section; unset, the server reads the stream as its
  `[service] node_id`, so it keeps the same consumer, and its pending
  entries, across restarts. Two events servers in one consumer group must
  have different node ids, or set different `consumer_name`s. A stored
  `event_bus` row from an earlier release still holds a random
  `consumer_name`; it is ignored. Separately, every binary that stores its
  sections now reads a key the file changed between its first start on a
  database and its second; before, the first start's value stood.
- **v0.25.529: a host that does not reach its own advertised address
  works without the loopback fix** (#335). A SIP service whose
  `[media] public_ip` does not come back to the host (a cloud VM behind
  a 1:1 NAT) now gives peers on the host the local address instead in
  Contact, Record-Route and SDP; it logs that once at startup. Hosts that
  reach their address, and peers elsewhere, see no change. The address
  on the loopback can stay.
- **v0.25.528: the media server's `[auth]` is the file's alone** (#367).
  With no `tokens` it no longer makes a random one at each start: a file
  with auth on and no token (and no `FCP_MEDIA_AUTH_TOKENS`) is refused,
  as every other binary's is. Its `auth` section is no longer stored, and
  the stored copy an earlier release wrote, tokens included, is deleted at
  the first start. `config_audit_log` still holds those values
  (`service = 'media'`, `section = 'auth'`); rotate the tokens if the
  database's readers should not have had them.
- **v0.25.744: the stored configuration holds no node's settings and no
  secrets** (`docs/CONFIGURATION_IN_DATABASE.md`, C0). Every binary that
  stores its sections in `config_settings` keeps its own addresses, RTP
  ports, listeners, directories, files, device, region and connections
  from its file, and every secret from its file and environment; neither
  is stored, and a row an earlier release wrote is rewritten without them
  at the node's first start (`updated_by = 'scrub'`). Migration 184 takes
  the secrets out of `config_settings` and `config_audit_log` beforehand,
  and the password out of any stored URL. A secret that was set only
  through `/api/v1/config`, and is in no node's file or environment, is
  gone after the upgrade: put it in the file or environment first. That
  route now refuses a section holding a secret or a node's own setting
  (`400`), records the signed-in caller as who made a change, and every
  section's version comes from one sequence, so no change is missed.
  `[pbx] enabled = false` is no longer turned back on at each start.
  The SBC reads its stored sections before it builds admission, header
  manipulation, STIR/SHAKEN, NAT, SIPREC and LCR, so a stored change
  reaches them at the next start; the conference server applies a stored
  `[conference]` or `[ai]` change without a restart.
- **v0.25.746: a key that is never read is warned of** (Q11 of
  `docs/CONFIGURATION_IN_DATABASE.md`). The registrar, API gateway, jobs,
  backup and link print `WARN <service>: \`<key>\` is never read (…)` at
  start for each such key their file sets: the registrar's
  `default_expires`, `min_expires` and `max_expires`, every `service_type`,
  the gateway's and jobs' `[redis] pool_size` and `connection_timeout`, and
  the gateway's `[cors] allow_credentials`. They still start. A later
  release refuses them, so take them out of the files now. Every setting,
  and whether it is read, is in `docs/SETTINGS.md`.
- **v0.25.747: the SBC warns of keys it never reads** too, as the
  services of v0.25.746 do: in `[core.security]` `media_acl`,
  `max_headers`, `max_uri_length`, `block_suspicious_uris`,
  `validate_source_ip` and `max_tracked_sources`; in `[core.nat]`
  `stun_servers`, `turn_servers`, `force_rport`, `enable_srtp`,
  `xdp_enabled`, `xdp_interface` and `xdp_mode`; `[core.rate_limit]`
  `global` and `per_ip.auth_attempts`; `[core.admission]`
  `include_retry_after`; `[core.metrics]` `enabled`,
  `per_source_ip_metrics` and `max_source_ip_entries`; `[core.siprec]`
  `include_metadata`; `[core.stir_shaken]` `signing_cert_path`;
  `[core] transports`; and in `[core.b2bua]` `max_forwards`,
  `relay_provisional_responses`, `insert_record_route`, `forking.mode`,
  `forking.propagate_cancel`, the four `media_anchoring.anchor_for_*`,
  `media_anchoring.rewrite_sdp_connection`, and `transfer.validate_refer_to`,
  `loop_detection`, `max_transfer_depth`, `send_notify_progress` and
  `cleanup_on_failure`. The shipped files set none of them. STIR/SHAKEN
  signing no longer asks for `signing_cert_path`: the key and
  `signing_cert_url` are enough.
- **v0.25.748: the call manager warns of keys it never reads** too:
  `[registrar]` `default_expires`, `min_expires` and `max_expires`;
  `[calls]` `call_timeout_seconds` and `enable_refer`; `[media]` `codecs`;
  `[queue]` `default_tenant_id`; `[presence]`
  `subscribe_rate_limit_per_aor`, `publish_rate_limit_per_aor` and
  `federation`; `[stir_shaken]` `signing_cert_path`; and in `[b2bua]` the
  keys v0.25.747 lists for the SBC's `[core.b2bua]`. The shipped
  call-manager files set the first six; they are taken out. `[events]`
  `redis_channel` and `redis_stream_key` are refused at start, as before.
- **v0.25.749: the conference, IVR, voicemail and media servers and the
  WebRTC gateway warn of keys they never read** too: `[media] codecs` on
  the conference, IVR and voicemail servers; the conference server's
  `[conference]` `enable_vad` and `default_max_participants` (a room's
  limit is its meeting's); the IVR's `[flows]` `tts_api_key` and
  `audio_path`; the voicemail server's `[voicemail]` `beep_audio_path`
  (the beep is a generated tone); the media server's `[media]`
  `public_ip` (also set by `FCP_MEDIA_PUBLIC_IP`) and `[service]`
  `shutdown_timeout_secs`, and the gateway's `[service]`
  `shutdown_timeout_secs`, which were only logged; and in `[b2bua]` the
  keys v0.25.747 lists. The shipped conference files set `codecs` and
  `enable_vad`, and the media server's `shutdown_timeout_secs`; they are
  taken out.
- **v0.25.750: the admin, events and presence servers warn of keys they
  never read** too: the admin's `[service] service_type` (the binary is
  always the admin), `[storage] min_connections` (the pool keeps no
  minimum) and `[api] provisioning_auth_token` (warned of at start since
  v0.25.323, now by the same check as every other key); the events
  server's `[websocket] max_message_size`, `[event_bus] buffer_size` and
  `[upstream] call_manager_url`; the presence server's `[service]
  shutdown_timeout_secs` and `[presence] max_subscriptions`. The shipped
  admin files set `service_type`, the events files `max_message_size` and
  `buffer_size`, and the presence files `shutdown_timeout_secs`; they are
  taken out.
- **v0.25.751: the settings store's tables** (`docs/CONFIGURATION_IN_DATABASE.md`
  C2a). Migration 185 adds `settings` (a row per key and layer, a secret
  sealed in its `sealed` column or named by a secret-manager reference) and
  `settings_history`, and platform administrators can change them under
  `/api/v1/system/settings`. Nothing reads them to run a node yet: every
  binary still takes its configuration from its file, `config_settings` and
  `/api/v1/config` work as before, and a value saved there takes effect
  only once delivery (C3) and each binary's move (C5–C8) land. The tables
  are not synced to sites. The sealed column is in the re-encrypt pass, and
  a backup holds them with the rest of the database.
- **v0.25.752: `config_settings` imported into the settings store, once**
  (`docs/CONFIGURATION_IN_DATABASE.md` C2b). Migration 186 adds
  `settings_imports` and `settings_conflicts`. The first time the upgraded
  admin starts with `_system` rows in `config_settings`, it imports them
  by §2.7's rule (values that differ from the defaults; a node's own keys
  never taken from the shared row; where two rows disagree on a platform
  value the first stands and a conflict is listed at
  `/api/v1/system/settings/conflicts`), saves it as one change by
  `fcp-admin (upgrade import)`, and records it so it is not made again; a
  value a service would refuse is left out and named in the import's
  record. The nodes still read `config_settings` and their files until
  delivery (C3), so nothing a node runs with changes. `/api/v1/config`
  writes go to both stores, checked against the catalog, so a value
  saved there that a service would refuse is now refused (400). New on
  the admin's command line, run with its configuration while it is down:
  `fcp-admin --export-settings [FILE] [--include-secrets]`,
  `--import-settings FILE [--service KIND [--node ID]] [--dry-run]
  [--confirm-lifelines]` and `--reset-setting KEY [--service KIND]
  [--node ID]`. An export holds sealed secrets only with
  `--include-secrets`; written to a file, it is made readable by its owner
  alone.
- **v0.25.453: an emergency test call (`933`) is answered by the call
  manager** (`docs/E911.md` "Test calls"), which reads back what a live
  call would carry and calls no carrier. Migration 120 gives every tenant
  `test_call_mode = 'local'`. A tenant that relied on its carrier's test
  service sets `test_call_mode` to `carrier` on `/api/v1/emergency/config`
  or the Emergency page.
- **v0.25.496: system prompts have no tenant** (`docs/TENANT_SCOPE.md`
  §3.2). Migration 133 moves the prompts the call manager and conference
  server seeded into their default tenant (`is_system`) to the platform:
  every tenant hears them, and the default tenant's edits to them are
  every tenant's. Where two tenants held a system row of one name and
  language, the newer becomes the system prompt and the other stays its
  tenant's, as an override. While an upgrade runs, a node of an earlier
  release cannot read a prompt without a tenant: it speaks those prompts
  with TTS, and an earlier admin answers 500 on its prompt list, until it
  is upgraded. New system prompt audio goes under `<prompts_dir>/system/`;
  files already under the default tenant's directory stay where they are.
- **v0.25.497: an audit row belongs to the tenant acted on**
  (`docs/TENANT_SCOPE.md` §3.3, `docs/COMPLIANCE.md`). From this release
  a platform administrator's action on a tenant is that tenant's row, and
  the platform's own actions have no tenant. Rows written before it stay
  under the actor's tenant: a platform administrator's earlier actions on
  other tenants are in the platform administrator's own tenant (the
  default tenant for the static token), and those tenants' administrators
  do not see them. Migration 134 adds `actor_tenant_id`, empty on the
  earlier rows.
- **v0.25.498: tokens without a maker are held to a tenant administrator**
  (`docs/API_TOKENS.md`, `docs/TENANT_SCOPE.md` §3.7). A token made with
  the static token or before makers were recorded — a legacy `admin` or
  `*` token among them — no longer reaches system configuration (`/config`,
  encryption, firmware images) or tenant creation. An integration that used
  one for those uses the static token instead; for anything else, replace
  the token with one made by a person and scoped to what it needs. The same
  release refuses a call another tenant's flow (a flow without a tenant is
  still anyone's until assigned on the Flows page), parks `*70` in the lot
  of the parker's location, and marks bound numbers `assigned`
  (migration 135).
- **v0.25.514: the audit log's links and reads** (`docs/COMPLIANCE.md`,
  #342). Migration 137 adds `api_request_id` to the audit log and the
  deletion log, and `via` to the deletion log, all empty on earlier rows.
  More reads are audited (exports of the audit and deletion logs, recording
  downloads, an administrator's voicemail reads, SIP messages), so the log
  grows faster for a tenant that reads them often. `GET /config/audit`
  without `service` now lists every service's changes, where it listed
  `_global`'s: a script that relied on that passes `service=_global`. A
  message deleted from the voicemail menu names the mailbox owner's
  username, not `phone:<mailbox>`.
- **v0.25.515: names and greetings** (`docs/USERS.md` §7b,
  `docs/VOICEMAIL.md`, #343).
  - **Names.** Migration 138 adds a user's `first_name` and
    `last_name`. SCIM's `name.givenName` and `name.familyName` and single
    sign-on's `given_name` and `family_name` now fill them, where they
    were folded into the display name. A display name that is only the
    two is no longer kept.
  - **Greetings.** Migration 138 adds a mailbox's `greeting_choice` and
    `greeting_name`. A mailbox that had a greeting of its own is set to
    `own`, so its callers hear what they did. Every other mailbox is on
    the default: the greeting with the owner's name when they have a
    first and last name, the standard greeting otherwise. A new mailbox
    no longer gets an unavailable greeting spoken from its display name.
  - **One greetings directory.** In the compose stack the admin now
    mounts `voicemail-data` and writes greetings to
    `/var/lib/fcp/voicemail/greetings`. Before this, the greetings it
    made were in its own `/tmp`, and callers never heard them: upload
    them again. A call manager from source sets `[media]
    voicemail_greetings_dir` to the directory the admin and the voicemail
    server use.
  - **During the upgrade.** A node of the previous release that writes a
    mailbox drops its personalized greeting row, since that release does
    not know the type. The greeting is made again the next time the
    mailbox or its owner's name changes. Until then callers hear the
    standard greeting.

- **v0.25.681: prompts in their own volume.** The compose admin kept
  uploaded and spoken prompts in its container's `/tmp`, where no node
  that plays them could open them and an upgrade lost them; it now writes
  them to the `prompts` volume at `/app/data/prompts`, which the call
  manager, IVR, voicemail and conference server mount at the same path,
  and backups hold it. A prompt uploaded before is gone with the old
  container: upload it again. The call manager's system prompts, kept in
  `call-manager-data` until now, are spoken again into the new volume at
  its first start. Profile pictures move from `/tmp` to `admin-data`;
  those uploaded before are likewise gone.

- **v0.25.685: a number is refused, not replaced, and hunt groups have a
  tenant** (`docs/LOCATION_DIAL_PLANS.md` L0). `POST /extensions` with a
  number that is already an extension used to replace that extension
  silently; it is now refused (409), as is any number a parking lot, a
  queue, a meeting room or a user's own extension already answers, each
  checked against the others. A node's `[pbx.hunt_groups."<n>"]` gains
  `tenant` (`tenant-<uuid>`); a group without one is the default tenant's,
  and another tenant's caller dialing its number no longer reaches it —
  set `tenant` on a group meant for any other.

- **v0.25.769: account codes in a call manager's file start blocking
  calls** (`docs/CONFIGURATION_IN_DATABASE.md` C9c2). `[pbx.cmc]` and
  `[pbx.fac]` were read and never acted on before this release. At its
  first start a call manager moves them into its default tenant, and from
  then a call to a number they name is answered and asked for its codes:
  a wrong or missing code ends the call unplaced, and `[pbx.fac]
  enabled = true` with no `valid_codes` refuses every call it names.
  Before upgrading, remove from each call manager's file the sections you
  do not mean to enforce, or set `enabled = false`. Afterwards they are
  kept at Operations › Account Codes (`/api/v1/account-codes/…`), and a
  wrong authorization code counts toward the caller's PIN lockout. Emergency
  calls are never asked.

- **v0.25.770: header rules are the platform's** (`docs/CONFIGURATION_IN_DATABASE.md`
  C9d1). The SBC's `[core.header_manipulation] rules` and the call
  manager's `[header_manipulation] rules` move at each node's first start to
  one table every node reads. Nodes that kept different rules under one name
  now all run the first moved; the others' differences are named in their
  import reports. Check System › Header Rules after the upgrade.
- **v0.25.771: address lists are access rules** (`docs/CONFIGURATION_IN_DATABASE.md`
  C9d2). The SBC's `[core.security] signaling_acl` and the call manager's
  `[security] acl` move at each node's first start to `sip_source_rules`
  as access rules naming the service, translated to the same decisions. Every
  node of a kind now runs the first moved list, so a node whose file had none
  refuses what it refuses; a node whose list differed keeps refusing what its
  file's list refuses until the list is removed from its file, and its import
  report names the difference. The nodes read the table before their SIP
  port opens and keep a copy as `<node>.access-rules.json` beside their
  settings file (back it up with it); one that can read neither does not
  start. Check System › Sign-in security › Access rules after the upgrade,
  then remove the lists from the files.
- **v0.25.775: push apps and speech providers are the platform's**
  (`docs/CONFIGURATION_IN_DATABASE.md` C9e). A call manager's or
  registrar's `[[push.apns]]`, `[[push.fcm]]` and `[push.relay]` move at its
  first start to `push_apps`, the node reading each `key_file` and
  `service_account_file` so the key itself is sealed in the database: the
  files need not stay on every node once moved, and an app whose file the
  node cannot read refuses the move (put the file where the node reads it,
  or add the app at System › Push Apps). Every call manager and registrar
  then pushes with every stored app; a node whose file named a different key
  for a team uses the first moved, and its import report names the
  difference. A stored key is opened with the master key the admin sealed
  it under, so a call manager or registrar that pushes needs encryption at
  rest configured as the admin has it (the compose stack gives every
  database service the same); one that cannot open them logs so and pushes
  with its file's `[push]`. The TTS server's `[[tts.providers]]` and `[stt.providers]`
  move to `speech_accounts` as rows without a tenant (Speech › Platform
  providers); the server reads them at startup, so a change there is taken
  at its next start. `--check-config` no longer requires a provider in the
  file or an `[stt] default_provider` among the file's recognizers; the
  server refuses to start only with no provider at all, stored or the
  file's. Remove the moved tables from the files afterwards.
- **v0.25.773: the SBC and the call manager start without their database**
  (`docs/CONFIGURATION_IN_DATABASE.md` C9d2, the lazy store). A node whose
  Postgres cannot be reached starts on its last-known-good settings and
  saved access rules, its `database` check failing (`/ready` 503) until it
  connects; its migrations run on that first connection, before anything
  is served. Upgrade order is unchanged: a node of this release meeting a
  schema from a later one (or a key ring under another KEK) at start still
  exits naming it. Only when the database was unreachable at start and
  refuses once reached does the node stay up and not ready, logging the
  refusal at each try: watch `/ready` (or the Services page), not only the
  process.
- **v0.25.774: SIPREC servers and rules are the platform's**
  (`docs/CONFIGURATION_IN_DATABASE.md` C9d3). An SBC's `[core.siprec]
  servers` and `rules` move at its first start to the `siprec` table; every
  SBC then records to the same servers by the same rules, its own `policy`
  still saying whether it records. A server or rule another SBC moved
  first stands, and the import report names the difference. `[core.siprec]`
  no longer refuses a policy without a server. Check System › SIPREC after
  the upgrade, then remove the servers and rules from the files.
- **v0.25.776: platform webhooks and least-cost routes are the table's**
  (`docs/CONFIGURATION_IN_DATABASE.md` C9f1). A call manager's
  `[events] webhooks` move at its first start to `webhook_endpoints` as the
  platform's, and every call manager posts to those; an unknown event
  category now refuses the move where it was ignored. An SBC's
  `[core.lcr] routes` move to `lcr_routes` as the platform's, naming the
  moved platform trunks; a prefix with `*` or `#` refuses the move. A node
  of an older release fails its trunk refresh once a platform route exists
  and keeps the trunks it had: upgrade every call manager and SBC in one
  pass. Check System › Platform Webhooks and System › Platform LCR after
  the upgrade, then remove the entries from the files.
- **v0.25.779: DID routes are numbers' destinations, and the gateway's
  emergency numbers the tenants'** (`docs/CONFIGURATION_IN_DATABASE.md`
  C9f2). An IVR's `[[flows.routes]]` and a voicemail server's
  `[[voicemail.routes]]` move at its first start to line bindings on the
  numbers they name (`ivr` with the flow, `voicemail` owned by the
  mailbox's owner), making a number that `phone_numbers` did not hold; a
  route whose `did` is not a phone number, or whose flow or mailbox is not
  there, refuses the move. The WebRTC gateway classifies by every tenant's
  emergency numbers from the admin; its `[e911]` lists move only when every
  entry is in some tenant's emergency configuration or the defaults —
  add the others to the tenants that dial them first. Upgrade the admin
  before the gateway. Check Phone Numbers after the upgrade, then remove
  the routes and lists from the files.
- **v0.25.780: `/api/v1/config` is gone** (`docs/CONFIGURATION_IN_DATABASE.md`
  C10). `GET/PUT/DELETE /api/v1/config/{service}/{section}`, its
  `validate` and `/api/v1/config/audit` answer 404, and the Audit Log page
  has no Config changes tab: settings are read and changed at
  System › Configuration and `/api/v1/system/settings`, and their history
  is that page's History (`/api/v1/system/settings/history`). A script that
  wrote a section there writes its keys to `PUT /api/v1/system/settings`
  instead. `config_settings` and `config_audit_log` stay, unwritten by any
  node since C8: the admin still imports `config_settings` once when it
  first starts on an older database, `POST /system/settings/import` with
  `from = config_settings` still reads it, and the admin keeps the realm its
  stored SIP hashes were made in there. A site's heartbeat now carries its
  settings version and its nodes' pending restarts, which the cloud's Sites
  page shows; an older link sends none and the page shows a dash.
- **v0.25.781: the events server's URL is pinned on the bridge network.**
  In the compose stack the services on the host's network reach the
  events server at `127.0.0.1:8081` and the admin and `fcp-backup` at
  `fcp-events-server:8081`, but `events.server_url` is one platform
  setting: the upgrade's import kept whichever came first and the other
  side ran on an address it cannot reach (on D8 the admin's live events
  were refused). The admin and `fcp-backup` now pin their own
  (`FCP_ADMIN_EVENTS_SERVER_URL`, `FCP_BACKUP_EVENTS_SERVER_URL`, new
  overrides set in `docker-compose.yml`) and their seeds no longer set it. After the upgrade, check System › Configuration:
  the platform's `events.server_url` should be
  `http://127.0.0.1:8081/ingest`; if it is the bridge's address, set it
  there, and settle the import's conflict on it.
- **v0.25.782: the old configuration store is read by nothing but the
  admin's once-only import** (`docs/CONFIGURATION_IN_DATABASE.md` §7,
  after C10). The realm the stored digest hashes were made in moves from
  `config_settings` to `sip_hash_realm` (migration 197 copies it).
  `POST /api/v1/system/settings/import` refuses `from = config_settings`
  (400): the admin imported those rows at its first start on them. A
  subject export or erasure no longer reads `config_audit_log` (no
  `config_changes` class). The next release drops `config_settings` and
  `config_audit_log`, and with them the configuration history from before
  the settings store (the page's History has every change since C2a): run
  this release first, so an admin that never started on the store has
  imported the old rows.
- **v0.25.783: `config_settings` and `config_audit_log` are dropped**
  (migration 198), with migration 184's sequence and functions, and the
  configuration history from before the settings store with them. The
  migration refuses a database whose `config_settings` holds service rows
  the settings store never imported, naming v0.25.782: start that
  release's admin on it first. An import made before shows `source =
  config_settings` in the settings' imports still. `POST
  /system/settings/import` with `from = config_settings` says the store is
  gone (400).
- **v0.25.787: migration 198 corrected before any deployment ran it.** As
  first released (v0.25.783) its guard counted the admin's record of the
  SIP realm, which migration 197 moves, so a database started fresh on
  v0.25.781 was refused unless v0.25.782 ran between. The guard now leaves
  that row out. Migration 198 was edited in place: no deployment had run
  it (the nightly's upgrade found it, and D8 was held at v0.25.781), and a
  database that had would be refused by the edited checksum. Upgrade from
  v0.25.781 to v0.25.787 or later, never to v0.25.783–786.
- **v0.25.805: a transfer is held to the class of service of whoever asks
  for it, and calls count their hops** (`docs/SETTINGS_AUDIT.md` §2.1–2.3).
  A blind transfer the node carries out, or the API asks for, is checked
  as a call the referrer places. That means the referrer's class, or the
  transferred party's when the referrer is no user. When neither is a
  user, only a transfer to somewhere internal goes ahead. A refusal is
  answered 403 with a Reason. Before, a user barred from international
  calls could transfer an inbound caller to an international number. A
  transfer the class forbids now fails: check the classes of users who
  transfer callers out, or set `[b2bua.transfer] validate_refer_to =
  false` to keep the old behaviour. Every leg a node starts now carries
  one Max-Forwards fewer than its call arrived with, never more than
  `[b2bua] max_forwards` (70, at least 1), and an INVITE that arrives with
  none left is answered 483 Too Many Hops, so a routing loop between nodes
  ends. The transfer policy now tells an attended transfer (a Refer-To
  naming a call to replace) from a blind one: `attended_only` refused
  every attended transfer and `blind_only` let them through.
- **v0.25.806: limits that were written and never read now hold**
  (`docs/SETTINGS_AUDIT.md` U2). A REGISTER asking for less than
  `[registrar] min_expires` (60 unless set) is answered 423 Interval Too
  Brief with `Min-Expires`, where it was raised to the minimum; one asking
  for more than `max_expires` (86400) gets that, and one naming none
  `default_expires` (3600). The presence per-presentity rates
  (`subscribe_rate_limit_per_aor` 50, `publish_rate_limit_per_aor` 60 a
  minute) are their own, where a presentity was held to the per-address
  rate; the presence server's `max_subscriptions` default is now 0 (no
  limit) and, when set, a SUBSCRIBE past it is answered 503 with
  Retry-After. The events server closes a WebSocket that sends a message
  over `websocket.max_message_size` (1 MiB) and drops a client that lets
  4,096 events pile up unread. The media server and the WebRTC gateway cut
  connections still open `service.shutdown_timeout_secs` (30) after a stop,
  where they waited however long. The API gateway's cache shares one Redis
  connection, and it and the job queue connect within
  `redis.connection_timeout` (5 s). A setting left at its default changes
  nothing a phone or client following the RFCs would notice.
- **v0.25.807–808: a call recording plays at its own speed, and a
  wideband call keeps its band.** A recording with a G.722 leg was 16 kHz
  audio under an 8 kHz header and played at half speed, an octave down
  (forge-media v2026.12.13.1 resamples each leg to the file's rate).
  Recordings, voicemail messages, recorded greetings and names made before
  the upgrade on such calls stay that way; delete them and make them again.
  From v0.25.808 a recording is 16 kHz when either leg is G.722 or Opus, so
  those files are twice the size of an 8 kHz one.
- **v0.25.809: codecs, the longest call, and the SBC's addresses**
  (`docs/SETTINGS_AUDIT.md` U3). `[media] codecs` on the call manager, IVR
  and voicemail server is read at last. Empty, the new default, changes
  nothing. A file that set it, as many did with a list once written and
  never read, now keeps what the node offers and answers to those codecs,
  in that order: check the list or remove it. A call whose codecs the
  list leaves out entirely is still answered, transcoded where the media
  is anchored. `[calls] max_call_duration_secs` (0, no limit) ends an
  answered call at that length on both legs, with the record's reason
  saying so. Emergency calls are never cut. On the SBC, `[core.nat]
  external_ip` and the SIPREC recording directory apply to new calls
  without a restart, and `[core.metrics]` per-address counting is live.
  The admin's `[storage] max_connections` is bootstrap: keep it in the
  admin's file, not the store. Its `[cluster] redis_url` may be kept in
  the store as the node's own.
- **v0.25.810: the SBC's transports, sources tracked and signing
  certificate are read** (`docs/SETTINGS_AUDIT.md` U4). `[core] transports`
  decides whether the SBC serves UDP and TCP on `--bind`: the default
  `["Udp", "Tcp"]` changes nothing, and an edge for TLS or WSS alone lists
  only those. Without `Udp` the SBC does no UDP at all. Listing `Tls`, `Ws`
  or `Wss` without its bind is refused at start. `[core.security]
  max_tracked_sources` (100,000) is how many sources the per-source limits
  track at once, where 100,000 was fixed in the SIP stack; 0 is refused.
  `[core.stir_shaken] signing_cert_path`, when set, is checked against
  `signing_key_path` by whatever signs (the SBC or the call manager): a
  certificate for another key, an expired one or one not yet valid refuses
  the signer, and one expiring within 30 days is warned of. A file that
  set it to a certificate that does not match its key stops signing at
  the upgrade. `[b2bua.transfer] max_transfer_depth` caps how many times
  one call may be transferred (`0`, no cap, is the new default where 5 was
  written and never read); a transfer past it is refused 403.
- **v0.25.811: the settings no binary read are gone, and a file that sets
  one is refused at start** (`docs/SETTINGS_AUDIT.md` U5). Since
  v0.25.746–750 each was accepted with a warning naming it; now it is an
  unknown key, like a typo, and `--check-config` says which. Remove them
  before upgrading:
  - every B2BUA (call manager, SBC `[core.b2bua]`):
    `relay_provisional_responses`, `insert_record_route`,
    `forking.mode`, `forking.propagate_cancel`, the four
    `media_anchoring.anchor_for_*`, `media_anchoring.rewrite_sdp_connection`,
    and `transfer.loop_detection`, `send_notify_progress` and
    `cleanup_on_failure`;
  - the SBC: `[core.security]` `media_acl`, `max_headers`,
    `max_uri_length`, `block_suspicious_uris` and `validate_source_ip`;
    `[core.nat]` `stun_servers`, `turn_servers`, `force_rport`,
    `enable_srtp` and the three `xdp_*`; `[core.rate_limit]` `global` and
    `per_ip.auth_attempts`; `[core.admission] include_retry_after`;
    `[core.metrics] enabled`; `[core.siprec] include_metadata`;
  - the call manager: `[calls]` `call_timeout_seconds` (the longest call
    is `max_call_duration_secs`) and `enable_refer` (`[b2bua.transfer]
    policy = "deny"`); `[events]` `redis_channel` and `redis_stream_key`;
    `[queue] default_tenant_id`; `[presence.federation]`, with the
    unfinished federation code;
  - `[service] service_type` on the registrar, API gateway, jobs and
    admin; `[redis] pool_size` on the API gateway and jobs; the gateway's
    `[cors] allow_credentials`; the admin's `[api]
    provisioning_auth_token` and `[storage] min_connections`;
  - the events server's `[event_bus] buffer_size` and the whole
    `[upstream]` section; the presence server's `[service]
    shutdown_timeout_secs`; the IVR's `[flows]` `tts_api_key` and
    `audio_path`; the voicemail server's `[voicemail] beep_audio_path`;
    the conference server's `[media] codecs` (its codecs are
    `[conference] allowed_codecs`), `[service]
    config_reload_interval_secs`, and `[conference]` `enable_vad` and
    `default_max_participants`;
  - the media server's `[media]` `public_ip` (with `--public-ip` and
    `FCP_MEDIA_PUBLIC_IP`, which the compose file set) and `xdp_enabled`,
    `xdp_interface` and `xdp_mode`, and `[storage]` `read_replica_url`
    and `max_replica_lag_secs`. Migration 199 deletes any stored rows of
    these four store keys.

  Nothing a node did changes: every one of these was parsed and ignored.
  The call manager's `[stir_shaken] signing_cert_path` stays: it is
  read since v0.25.810.
- **v0.25.813: a key the store takes after a node's import is taken from
  its file once.** A node imports its file into the store once; a key that
  was bootstrap or never read then was left out of that import. When
  v0.25.810 made 39 such keys store keys, a node upgraded from an earlier
  release dropped its file's value for them, and none was in the store: an
  admin upgraded to v0.25.810–812 ran without `[cluster] redis_url` (no
  Cluster, Services or Logs page, no shared rate limits or sign-in blocks),
  and every other node fell back to the default for the keys its file set
  (`registrar.*_expires`, `media.codecs`, the B2BUAs' transfer limits and
  the rest of `fcp_settings::promoted::PROMOTED`). From v0.25.813 a node
  keeps its file's value for a promoted key until its import of that
  release is recorded, asks for it at its next start, and the admin writes
  what the file sets by §2.7's rules (a value already in the store stands,
  a different one is a conflict on System › Configuration). Upgrade from
  v0.25.809 or earlier straight to v0.25.813; a deployment already on
  v0.25.810–812 gets its values back at the upgrade.
- **v0.25.838: SNMP moves under Feryx's enterprise number, 68132**
  (`docs/SNMP_GUIDE.md`). Every OID FCP sends or answers for moves from
  `1.3.6.1.4.1.32473`, RFC 5612's number for documentation, to
  `1.3.6.1.4.1.68132`, and so does every node's SNMPv3 engine ID, which
  carries the number. After the upgrade, load the new FCP-MIB (System ›
  SNMP › Download FCP-MIB) in each manager, change any rule keyed by OID,
  and make each v3 trap user again for the new engine IDs (System › SNMP ›
  Engines). Informs need nothing: FCP learns the manager's engine. Each
  engine starts counting boots again from 1 under its new ID.
- **v0.25.843: an SBC without a database refuses INVITEs from addresses
  no trunk names** (`docs/DEEP_TESTING_2.md` §9, D2a). An SBC running on
  its file alone (`[core.storage] enabled = false`, the default) used to
  admit an INVITE from any address and carry it to the core. It now
  answers 403 "no trunk configured for source" unless a trunk names the
  address (its `inbound_sources`, or its `hosts` when it lists none),
  as an SBC with a
  database always did, and an address that keeps trying is blocked
  (`docs/SIGN_IN_SECURITY.md` §2.3). Before upgrading such an SBC, look
  in its log for INVITEs from addresses its trunks do not name, and add
  each carrier's to its trunk. Loopback sources are the node's own and are
  still admitted.

### 5.5 Proved

- `crates/fcp-storage-postgres/tests/upgrade.rs`: this release opens an
  empty database; a migration from a later release is recorded as
  applied; this release refuses to start, naming it (`999999 … missing`);
  and with a shipped migration's checksum changed, refuses that too
  (`migration 1 … modified`).
- `crates/fcp-cluster/src/versions.rs` tests the grouping, the summary,
  the skew appearing, changing and resolving, and the metrics;
  `crates/fcp-cluster/tests/versions.rs`, against Redis: two nodes on
  one release say nothing, a third on another is grouped apart and
  said as `system.version_skew` with who is on what, the admin's
  reader counts the skew from the heartbeat records, and the odd node
  shutting down is said as one release again.
- `crates/fcp-call-manager/tests/compose_stack.rs`: the compose call
  manager, clustered as its configuration ships, is on the admin's node
  list with this release, the stats and its own `/status` group it
  under it, and no skew.
- The nightly's stack job (`.github/workflows/images.yml`,
  `docs/DEEP_TESTING.md` D5c) does §5.3 with images every night: the
  stack comes up on the previous release (the last good scheduled run on
  main, its images and its compose project), carries a call that makes
  the tenant, users, sealed passwords, registrations and a record, is
  backed up, and is upgraded in place to the release just built. A call
  through the upgraded stack finds all of it, the record read back by
  the new release, and the call manager on the new version.
- The CI step `The migration discipline` runs `scripts/check-migrations.sh
  --self-test` — an add passes, a drop, a rename and a type change fail
  without the marker and pass with it — before checking the migrations.
