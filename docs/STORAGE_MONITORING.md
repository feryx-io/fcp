# Storage monitoring

Designed 2026-11-28 and agreed the same day on every recommendation (§ Questions), for D8 finding 75. Agreed before writing: disks per node with
warnings, the database's size and its largest tables, each tenant's usage by kind
(tenant administrators seeing their own), and sites reporting up their link.

## 1. What there is

- **Nothing reports space.**
  - No binary reads its filesystem: there is no `statvfs`, and no
    `sysinfo`/`fs2` crate. `libc` is in the tree.
  - Postgres's size is asked only by a test (`pg_total_relation_size` in
    `fcp-storage-postgres/tests/volume.rs`).
- **The service beacon** (`fcp_cluster::ServiceBeacon`, `fcp_core::service_health`)
  is the obvious carrier.
  - Every binary writes its record to Redis every 5 s, with `checks` (required or
    not, ok, error) and `load` (a map of counters).
  - The admin keeps the last record in `service_instances.last` (JSONB).
  - A site's records ride its link's heartbeat (`SiteHeartbeat.services`) into the
    same table with the site's id.
  - So new fields reach the admin from every node, including sites, with no new
    path.
- **What writes where:** each binary's directories, by its config keys:

  | Binary | Directories |
  |---|---|
  | call manager | `[media] recording_dir`, `prompts_dir`, `tts_cache_dir`, voicemail dirs; `[cdr] spool_dir` |
  | voicemail server | recordings, greetings |
  | conference server | `recordings_dir` (and HLS under it), announcements, TTS cache |
  | media server | `base_dir`, `prompts_dir`, `siprec_output_dir` |
  | TTS server | `cache_dir`, `voices_dir` |
  | admin | prompts, profile pictures, exports, firmware, captures, the call recordings it reaps |
  | backup | `work_dir` and restic's cache |
  | jobs | the CDR archive's `work_dir` |
  | link | `state_dir`, `firmware_dir` |
- **Rows that know their size:**

  | Table | Size column | Note |
  |---|---|---|
  | `voicemail_messages` | `size_bytes` | |
  | `prompts` | `file_size` | |
  | `conference_recordings` | `size_bytes` | |
  | `device_captures` | `size` | |
  | `firmware_images` | `size` | platform |
  | `brand_assets` | `size` | bytes in Postgres |
  | `cdr_archives` | `bytes` | |

  Rows that don't:
  - `call_recordings` (path, node, site; no size): the largest store of all.
  - `voicemail_greetings`.
  - Subject-export bundles (the size is inside their JSON).
  - HLS streams (no rows of their own beyond the recording's).
- **Alerts:** events (`system.backup_overdue`, `system.service_down`),
  "noticed once per lapse" (`backup_overdue_notices`), metrics through
  `fcp_api_core::MetricsSource` onto the admin's `/metrics`.

## 2. The model

**Disks, measured by each node.**

- Each binary names the directories it writes (the keys above) to its beacon.
- On a slow tick (60 s), the beacon `statvfs`es each one and groups them by
  filesystem (the `st_dev` of the directory), so a volume named by three keys is
  one disk.
- The beacon's record gains `disks`: per filesystem its mount point (best
  effort, from `/proc/self/mountinfo`), total, used, free, free inodes, and the
  directories on it by config key.
- The beacon's own checks gain `disk`. It is not required (a full disk should
  not take a node out of `/ready` by itself), and it fails when any filesystem is
  past the critical level.
- Docker volumes on one host share a filesystem, so the page groups the same
  device on the same host once.

**Levels and alerts** (platform settings, Q1):

| Level | Default |
|---|---|
| warning | used ≥ 80 % or free < 10 GB |
| critical | used ≥ 90 % or free < 2 GB |

- The admin's services sweep compares each node's disks against the levels. It
  publishes `system.storage_low` (node, mount, level, used, free) once per rise
  in level, and `system.storage_recovered` when a disk falls back below warning,
  noticed per (node, filesystem) in `storage_notices`.
- `/metrics` gains `fcp_disk_bytes{node,mount,kind="total|used|free"}`, so
  Prometheus can graph and alert as well.

**The database**, read by the admin hourly into `storage_samples`:

- `pg_database_size` and the 20 largest tables (`pg_total_relation_size`, with
  indexes and TOAST), with row estimates (`reltuples`).
- Partitioned CDRs are summed under their parent.
- On replicas, only the primary's size (replication lag is already on the cluster
  page).
- Kept 90 days (Q2), so the page can draw growth and an estimate of when the disk
  under Postgres fills.
- That disk is measured only where a node shares it (the compose stack's
  `postgres-data` is on the host's disk). A managed Postgres shows its size and
  growth without a limit.

**Each tenant's usage, from rows,** by kind:

| Kind | From | Note |
|---|---|---|
| recordings | `call_recordings` | gains `size_bytes`, written when the recording ends |
| voicemail | messages and greetings | `voicemail_greetings` gains `size_bytes` |
| conference recordings and streams | `conference_recordings` | |
| prompts | `prompts` | |
| captures | `device_captures` | |
| exports | subject-export bundles | `subject_requests.bundle_bytes` |
| database share | | estimated by CDR row count, labelled as an estimate |

- Each new size column is backfilled once, by the admin reading the files'
  sizes where it can see them, and by each node for its own files: the call
  manager for its recordings, the voicemail server for its greetings. A file no
  node can see stays unknown and is counted as "size unknown", never as zero.
- Bucket stores (captures, firmware, the CDR archive, HLS segments) are counted
  from the same rows. The provider's own quota is not read (Q3).
- Read hourly into `tenant_storage` (tenant, kind, bytes, files, at). Tenant
  administrators see their own on a Storage card.
- The platform sees every tenant's, sortable. A per-tenant quota is not in this
  design (Q4).

**Sites.**
- Their disks come up in the beacons on the link, which is already the path.
- Their database's size and largest tables go on the heartbeat
  (`SiteHeartbeat.storage`, read hourly by the site's admin).
- Their tenant usage is the site's own rows, which already ship up as records for
  recordings and voicemail.
- The cloud's page shows each site's disks and database beside the platform's.

## 3. The API and page

Under `/api/v1/system/storage` (platform administrators):

| Route | |
|---|---|
| `GET /disks` | every node's and site's, grouped by host and filesystem, with level |
| `GET /database` | size, largest tables, samples for the growth graph |
| `GET /tenants?sort=&cursor=` | usage by tenant and kind |
| `GET`, `PUT /levels` | the warning and critical thresholds |

Under `/api/v1/storage` (a tenant administrator, `storage_read`): their usage by
kind with its history.

**System › Storage** has three cards:
- **Disks.** A bar per filesystem: used, free, and its level's colour. Each lists
  its directories and the services writing to it.
- **Database.** Its size and growth graph, the largest tables, and the estimated
  days until full where the disk is known.
- **Tenants.** A sortable table of bytes by kind.

The Dashboard gets a Storage tile (the fullest disk and its level), and a node's
page on Services shows its disks. A tenant's Backups-style Storage page shows its
own usage.

## 4. Phases

- **T1, disks.**
  - The beacon's `disks` and `disk` check, with each binary naming its directories.
  - The admin's levels, `system.storage_low`/`_recovered` once per rise,
    `fcp_disk_bytes`, and the API.
  - Sites' disks follow by the existing path.
  - Proved against a tmpfs of known size filled past each level.
- **T2, the database.** `storage_samples` hourly, the largest tables, growth, the
  API.
- **T3, tenants.**
  - The size columns (`call_recordings`, `voicemail_greetings`, export bundles),
    written from now on and backfilled.
  - `tenant_storage` hourly; the platform's and the tenant's routes.
- **T4, the page.** System › Storage, the dashboard tile, the node's disks, the
  tenant's Storage page, and a browser test.
- **T5, sites.** `SiteHeartbeat.storage`, and the cloud's page showing sites.

## 5. Questions

1. **Thresholds:** platform-wide warning 80 % or 10 GB free, critical 90 % or 2 GB
   free, changeable on the page (recommended); or per node.
2. **History kept:** 90 days of hourly samples (recommended); or daily samples for
   a year.
3. **Buckets:** counted from our rows (recommended); or asked of the provider too,
   where it has an API (S3 has none for a bucket's size without listing it).
4. **Quotas:** not in this design, which is to see usage first (recommended); or a
   per-tenant storage quota enforced at upload and recording.
5. **A full disk and `/ready`:** reported, alerted, never taking a node out
   (recommended); or critical takes a recording node out of new calls.
