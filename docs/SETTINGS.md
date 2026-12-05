# Settings

Every setting of every service, generated from the catalog in `crates/fcp-settings` (`docs/CONFIGURATION_IN_DATABASE.md` §2.1). Do not edit: run `FCP_WRITE_SETTINGS=1 cargo test -p fcp-settings --test catalog` after changing a configuration struct, and CI compares the result.

Each setting is:

- **scope**: `platform` (one value for the deployment), `service` (every node of the kind) or `node` (one machine; may be set for the kind as a default);
- **applied**: `live` (taken without a restart), `restart` (with the reason a running process cannot take it), `bootstrap` (needed before the database is reached, so given by the node's file or environment and never stored), `never read` (accepted with a warning for one release, then refused) or `content` (records that move to a table of their own, §2.9);
- **secret**: stored sealed and never shown.

A key is written as the file writes it. `[]` stands for any entry of an array of tables and `*` for any name of a table of tables.

| service | binary | settings | read from |
|---|---|---|---|
| [registrar](#registrar) | `fcp-registrar` | 42 | its file, at startup |
| [api-gateway](#api-gateway) | `fcp-api-gateway` | 32 | its file, at startup |
| [jobs](#jobs) | `fcp-jobs` | 50 | its file, at startup |
| [backup](#backup) | `fcp-backup` | 26 | its file, at startup |
| [link](#link) | `fcp-link` | 30 | its file, at startup |
| [sbc](#sbc) | `fcp-sbc` | 151 | its file, at startup |
| [call-manager](#call-manager) | `fcp-call-manager` | 233 | its file, at startup |

## registrar

`fcp-registrar` still reads its file at startup, so until it moves to the store every change below takes a restart, whatever its mark says. The marks are what it will do once it has moved.


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live | Seconds to put in `Retry-After` when refusing. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.api_token` | string or none | secret | service | live | Bearer token for the operator routes — `/status` and `/drain`. `/health` and `/ready` never need it, so probes stay simple. A public bind requires this to be set (`docs/DEPLOYMENT_GAPS.md` §1.3). |
| `http.bind_address` | string (address) | `127.0.0.1:8083` | node | restart: the socket is bound at startup | Bind address for the health, status and drain endpoints. Loopback by default, like every other binary's; a non-loopback bind needs `api_token`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[push]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `push.apns` | records | secret |  | content: push apps, a table of their own with keys sealed (§2.9, C9) | Apple's push service, one entry per team. |
| `push.fcm` | records | secret |  | content: push apps, a table of their own with keys sealed (§2.9, C9) | Google's, one entry per project. |
| `push.max_expires` | integer or none |  | platform | live | The longest a push binding is kept (seconds): its app re-registers when it runs, and is woken when a call needs it. Seven days unless set. |
| `push.payload` | one of full, minimal | `full` | platform | live | What a call's push says about the caller: `full` (name and number) or `minimal` (only the call). |
| `push.relay` | records | secret |  | content: push apps, a table of their own (§2.9, C9) | A site's: no keys here, each push sent up the site's link for the cloud to send. The apps above are listed without their keys. |

### `[registrar]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `registrar.auth_enabled` | boolean | `true` | service | live | Challenge REGISTERs with SIP digest authentication. |
| `registrar.default_expires` | integer | `3600` |  | never read: the expiry is the device's, within siphon-rs's limits | Default registration expiry in seconds |
| `registrar.digest_uri_check` | boolean | `true` | service | live | Whether a digest must be signed for the Request-URI it arrives on (RFC 3261 §22.4). On, one signed for another URI is answered `400`; off, it is logged and accepted — for a client or a proxy on the way that signs another form of the address (SIPp signs `sip:<host>:<port>` unless given `-auth_uri`). |
| `registrar.max_expires` | integer | `86400` |  | never read: the expiry is the device's, within siphon-rs's limits | Maximum registration expiry in seconds |
| `registrar.min_expires` | integer | `60` |  | never read: the expiry is the device's, within siphon-rs's limits | Minimum registration expiry in seconds |
| `registrar.realm` | string | `fcp.local` | platform | live | The SIP realm digests are made in; the platform's, set once (`docs/SINGLE-NODE-SETUP.md`). |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | live | The tenant a registration names none of is taken to be in. |
| `service.drain_wait_secs` | integer | `0` | service | live | Seconds a drain waits for the devices registered here to register somewhere else before the node stops (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). A draining registrar grants short registrations, so they come back within the minute. Zero — the default — is what this binary always did: it stops where it stands. |
| `service.node_id` | string | `registrar-<random UUID>` |  | bootstrap | This node's id: its row on the Services page and its layer in the store. |
| `service.service_type` | string | `registrar` |  | never read: the binary is always a registrar | The kind of service, always `registrar`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.auth_block_secs` | integer | `900` | service | live | How long a source that failed authentication too often is blocked, in seconds (1 to 86,400). |
| `sip.max_auth_failures_per_source` | integer | `20` | service | live | Failed digest authentications from one source address within a minute before it is blocked for `auth_block_secs`: nothing from it is read until the block ends. Only wrong credentials answering a challenge this node issued count, and never from a source exempt from `max_messages_per_source`. `0` blocks nobody (`docs/EDGE_SECURITY.md` §2.8). |
| `sip.max_messages_per_source` | integer | `200` | service | live | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.sips_bind` | string (address) | `0.0.0.0:5061` | node | restart: the socket is bound at startup | SIP over TLS: where it listens. |
| `sip.tcp_bind` | string (address) | `0.0.0.0:5060` | node | restart: the socket is bound at startup | SIP over TCP: where it listens. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart: the listener's TLS identity is loaded at startup | The SIP listener's TLS certificate (PEM). |
| `sip.tls_key_path` | string or none (path) |  | node | restart: the listener's TLS identity is loaded at startup | The SIP listener's TLS private key (PEM). |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart: the socket is bound at startup | SIP over UDP: where it listens. |
| `sip.ws_bind` | string or none (address) |  | node | restart: the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart: the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart: the pool is sized when it is made | Connections to PostgreSQL the node may hold. |
| `storage.max_replica_lag_secs` | integer | `5` | service | live | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis this registrar's service beacon is written to, so the admin's Services page lists it (`docs/SERVICES.md`). Unset, it is not listed. |

## api-gateway

`fcp-api-gateway` still reads its file at startup, so until it moves to the store every change below takes a restart, whatever its mark says. The marks are what it will do once it has moved.


### `[backends.admin]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backends.admin.connection_timeout` | integer | `5` | service | live | How long connecting to the backend may take, in seconds. |
| `backends.admin.health_check_interval` | integer | `10` | service | live | How often the gateway probes this backend in the background; the last probe is what `GET /gateway/status` reports (seconds). |
| `backends.admin.health_check_path` | string or none |  | platform | live | Health check path. Unset, the kind's own: `/api/v1/health` for the admin backend, `/health` for the events server and jobs. |
| `backends.admin.url` | string (url) |  | platform | live | The backend's base URL, which requests under its prefix are sent to. |

### `[backends.events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backends.events.connection_timeout` | integer | `5` | service | live | How long connecting to the backend may take, in seconds. |
| `backends.events.health_check_interval` | integer | `10` | service | live | How often the gateway probes this backend in the background; the last probe is what `GET /gateway/status` reports (seconds). |
| `backends.events.health_check_path` | string or none |  | platform | live | Health check path. Unset, the kind's own: `/api/v1/health` for the admin backend, `/health` for the events server and jobs. |
| `backends.events.url` | string (url) |  | platform | live | The backend's base URL, which requests under its prefix are sent to. |

### `[backends.jobs]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backends.jobs.connection_timeout` | integer | `5` | service | live | How long connecting to the backend may take, in seconds. |
| `backends.jobs.health_check_interval` | integer | `10` | service | live | How often the gateway probes this backend in the background; the last probe is what `GET /gateway/status` reports (seconds). |
| `backends.jobs.health_check_path` | string or none |  | platform | live | Health check path. Unset, the kind's own: `/api/v1/health` for the admin backend, `/health` for the events server and jobs. |
| `backends.jobs.url` | string (url) |  | platform | live | The backend's base URL, which requests under its prefix are sent to. |

### `[cache]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cache.default_ttl` | integer | `60` | service | live | How long a cached response is served, in seconds. |
| `cache.enabled` | boolean | `false` | service | live | Enable caching (disabled by default for security — enable explicitly) |
| `cache.get_only` | boolean | `true` | service | live | Cache only GET requests' responses. |

### `[cors]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cors.allow_all_origins` | boolean | `true` | platform | live | Answer every origin's preflight; `allowed_origins` is then ignored. |
| `cors.allow_credentials` | boolean | `false` |  | never read: the CORS layer never allows credentials | Allow credentials |
| `cors.allowed_origins` | list of string | `[]` | platform | live | The origins browsers may call from, when `allow_all_origins` is off. |
| `cors.enabled` | boolean | `true` | platform | live | Answer browsers' cross-origin requests (CORS). |

### `[gateway]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `gateway.bind_address` | string (address) | `0.0.0.0:8000` | node | restart: the socket is bound at startup | Where the gateway listens: its public address. |
| `gateway.compression_enabled` | boolean | `true` | service | live | Compress responses a client accepts compressed. |
| `gateway.request_timeout` | integer | `30` | service | live | How long a request to a backend may take, in seconds. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[rate_limit]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `rate_limit.burst_size` | integer | `50` | platform | live | Requests a tenant may make at once above its rate before it is refused. |
| `rate_limit.default_requests_per_minute` | integer | `1000` | platform | live | Requests a minute each tenant may make. |
| `rate_limit.enabled` | boolean | `true` | platform | live | Limit each tenant's requests. |

### `[redis]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `redis.connection_timeout` | integer | `5` |  | never read: the cache opens one client, with its own timeout | How long connecting to Redis may take, in seconds. |
| `redis.pool_size` | integer | `100` |  | never read: the cache opens one client | Connections kept to Redis. |
| `redis.url` | string (url) | secret |  | bootstrap | The Redis the job queue, beacon and logs use. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.node_id` | string | `gateway-<random UUID>` |  | bootstrap | This node's id: its row on the Services page. |
| `service.service_type` | string | `gateway` |  | never read: the binary is always the gateway | Service type (always "gateway") |

## jobs

`fcp-jobs` still reads its file at startup, so until it moves to the store every change below takes a restart, whatever its mark says. The marks are what it will do once it has moved.


### `[cdr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr.batch` | integer | `500` | service | live | Records per batch, and how long a read waits for the first. |
| `cdr.batch_wait_ms` | integer | `200` | service | live | How long a read waits for the first record of a batch, in milliseconds. |
| `cdr.cache_secs` | integer | `60` | service | live | How long a tenant's rate plan and numbers are cached. |
| `cdr.claim_idle_secs` | integer | `60` | service | live | An entry a consumer has held this long without acknowledging is taken over: that consumer is gone. |
| `cdr.database_url` | string (url) | secret |  | bootstrap | The system of record the records are stored in. |
| `cdr.enabled` | boolean | `false` | service | restart: the processor is started at startup | Run the processor in this `fcp-jobs`. |
| `cdr.key_prefix` | string | `fcp:` | platform | restart: the stream is opened at startup | The nodes' Redis key prefix; the stream is `<prefix>cdrs`. |
| `cdr.max_connections` | integer | `10` | node | restart: the pool is sized when it is made | Database connections the processor may hold. |
| `cdr.region` | string or none |  | node | live | Region stamped on the events this processor publishes; falls back to `FCP_REGION`. |
| `cdr.retain_hours` | integer | `24` | service | live | Acknowledged entries are kept this long for replay before the stream is trimmed. |

### `[cdr_archive]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr_archive.database_url` | string (url) | secret |  | bootstrap | The system of record the archive is written from; it must be the primary, not a replica. |
| `cdr_archive.directory` | string or none (path) |  | node | live | The archive directory when `target = "directory"`. |
| `cdr_archive.enabled` | boolean | `false` | service | restart: the archive is started at startup | Run the CDR archive in this `fcp-jobs`. |
| `cdr_archive.every_secs` | integer | `3600` | service | live | How often a run starts. |
| `cdr_archive.grace_secs` | integer | `7200` | service | live | How long after a UTC day ends it is written. Records reaching the store later cost a second write of the day. |
| `cdr_archive.key_prefix` | string | `fcp:` | platform | restart: the publisher is made at startup | The Redis key prefix `cdr.archived` is published under. |
| `cdr_archive.max_connections` | integer | `4` | node | restart: the pool is sized when it is made | Database connections the archive may hold. |
| `cdr_archive.object_lock` | boolean | `false` | platform | live | Lock the objects of days a legal hold covers (S3 Object Lock's legal hold; the bucket must have Object Lock enabled), and unlock them when no hold does. |
| `cdr_archive.prefix` | string | `""` | platform | live | Prepended to every object key. |
| `cdr_archive.region` | string or none |  | node | live | Region stamped on the events; falls back to `FCP_REGION`. |

### `[cdr_archive.s3]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr_archive.s3.access_key_id` | string or none | secret | platform | live | Credentials; `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN` when unset. |
| `cdr_archive.s3.bucket` | string |  | platform | live | The bucket. |
| `cdr_archive.s3.endpoint` | string or none (url) |  | platform | live | The service's base URL; AWS's regional endpoint when unset. |
| `cdr_archive.s3.multipart_threshold` | integer | `268435456` | platform | live | Objects larger than this go in parts, of `part_size` bytes each (S3's minimum part is 5 MiB). |
| `cdr_archive.s3.part_size` | integer | `67108864` | platform | live | The size of each part of a multipart upload, in bytes. |
| `cdr_archive.s3.path_style` | boolean | `false` | platform | live | Address the bucket in the path (`endpoint/bucket/key`) rather than the host name (`bucket.endpoint/key`). Most self-hosted stores want this. |
| `cdr_archive.s3.region` | string | `us-east-1` | platform | live | The bucket's region, signed into each request. |
| `cdr_archive.s3.secret_access_key` | string or none | secret | platform | live | The secret of `access_key_id`. |
| `cdr_archive.s3.session_token` | string or none | secret | platform | live | A session token for temporary credentials. |
| `cdr_archive.s3.storage_class` | string or none |  | platform | live | `x-amz-storage-class` for the objects (`STANDARD_IA`, `GLACIER_IR`). |

### `[cdr_archive]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr_archive.target` | one of s3, directory | `s3` | platform | live | Where the archive is: a bucket (`s3`) or a directory (`directory`). |
| `cdr_archive.work_dir` | string or none (path) |  | node | live | Where objects are built before they are sent; the system's temporary directory when unset. Needs room for a tenant's largest day, compressed. |

### `[health]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `health.bind_address` | string (address) | `0.0.0.0:8082` | node | restart: the socket is bound at startup | Bind address for `/health` and `/ready`. |
| `health.enabled` | boolean | `true` | node | restart: the listener is started at startup | Serve `/health` and `/ready`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[redis]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `redis.connection_timeout` | integer | `5` |  | never read: the queue opens one connection, with the client's own timeout | How long connecting to Redis may take, in seconds. |
| `redis.pool_size` | integer | `20` |  | never read: the queue opens one connection | Connections kept to Redis. |
| `redis.queue_prefix` | string | `fcp:jobs` | platform | restart: the queue's keys are named at startup | Prefix of the job queue's Redis keys; every jobs node of a deployment uses the same. |
| `redis.url` | string (url) | secret |  | bootstrap | The Redis the job queue, beacon and logs use. |

### `[retry]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `retry.backoff_multiplier` | number | `2.0` | service | live | What each retry's delay is multiplied by, up to `max_delay`. |
| `retry.initial_delay` | integer | `10` | service | live | The first retry's delay, in seconds. |
| `retry.max_delay` | integer | `3600` | service | live | The longest delay between retries, in seconds. |
| `retry.max_retries` | integer | `5` | service | live | Retries before a job is given up as failed. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.node_id` | string | `jobs-<random UUID>` |  | bootstrap | This node's id: its row on the Services page. |
| `service.service_type` | string | `jobs` |  | never read: the binary is always jobs | Service type (always "jobs") |

### `[workers]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `workers.count` | integer | `the number of CPUs` | node | restart: the workers are started at startup | Jobs run at once. |
| `workers.job_timeout` | integer | `300` | service | live | How long one job may run, in seconds. |
| `workers.poll_interval` | integer | `5` | service | live | How long a worker waits before looking again at an empty queue, in seconds. |
| `workers.shutdown_timeout` | integer | `30` | service | live | How long running jobs are given to finish at shutdown, in seconds. |

## backup

`fcp-backup` still reads its file at startup, so until it moves to the store every change below takes a restart, whatever its mark says. The marks are what it will do once it has moved.


### `[backup]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backup.docker_socket` | string (path) | `/var/run/docker.sock` | node | restart: what restores can do is decided at startup from what is mounted | The Docker socket, present when restores are switched on by `docker-compose.restore.yml` (for a full restore, B3c). |
| `backup.key_ring` | string or none (path) |  | node | live | The master key ring, put in a snapshot only for a destination that asks (`include_key`). |
| `backup.paths` | table | `{}` | node | live | The files backed up, by name: each a directory this service has mounted (read-only), stored under `/files/<name>` in a snapshot. |
| `backup.pg_dump` | string (path) | `pg_dump` | node | live | `pg_dump`, of the server's major version or newer. |
| `backup.poll_secs` | integer | `30` | service | live | How often requested and scheduled runs are looked for, in seconds. |
| `backup.rclone` | string (path) | `rclone` | node | live | `rclone`, which restic runs for an rclone destination. |
| `backup.restic` | string (path) | `restic` | node | live | The restic binary. |
| `backup.service_paths` | table | `{}` | node | live | Where a path a service writes into a row is here: the service's directory, as it names it, to where it is mounted on this service (`/app/data/recordings` = `/data/call-manager/recordings`). A tenant's lost files are found and put back through it (B3b). |
| `backup.ssh` | string (path) | `ssh` | node | live | The `ssh` client restic's SFTP backend runs. |
| `backup.ssh_keyscan` | string (path) | `ssh-keyscan` | node | live | `ssh-keyscan`, which a destination's test pins its host key with. |
| `backup.work_dir` | string (path) | `/var/lib/fcp-backup` | node | restart: keys and restic's cache are laid out at startup | Where keys, known hosts and restic's cache are kept. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis, for this service's beacon and log lines; unset, neither. |

### `[events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `events.auth_token` | string or none | secret | platform | live | The bearer token the events server takes from services. `FCP_BACKUP_EVENTS_AUTH_TOKEN` wins. |
| `events.server_url` | string or none (url) |  | platform | live | The events server, for `system.backup_completed` and `system.backup_failed`; unset, none are sent. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.bind_address` | string (address) | `127.0.0.1:8096` | node | restart: the socket is bound at startup | `/health` and `/ready`, and the admin's API (`/v1/...`). |
| `http.token` | string or none | secret | service | live | The bearer token the admin's calls carry; unset, the API answers none. `FCP_BACKUP_API_TOKEN` wins. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `compact` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[restore]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `restore.compose_project` | string or none |  | node | live | The compose project whose services are stopped; unset, this container's own, from its labels. |
| `restore.drain_secs` | integer | `60` | service | live | How long a service is given to drain (calls let finish, new ones refused) before it is stopped, seconds. |
| `restore.keep_running` | list of string | `["postgres","redis","fcp-backup"]` | service | live | The compose services left running: the database the restore writes to, Redis, and this one. |
| `restore.pg_restore` | string (path) | `/usr/lib/postgresql/16/bin/pg_restore` | node | live | `pg_restore`, of the server's major version or newer. |
| `restore.start_commands` | list of string | `[]` | node | live | Shell commands run in order to start the services again, in place of Docker. |
| `restore.stop_commands` | list of string | `[]` | node | live | Shell commands run in order to stop the services, in place of Docker; and to start them again. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.node_id` | string | `backup-1` |  | bootstrap | This node's id: its row on the Services page. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's database: what is backed up, and where the destinations and runs are kept. `FCP_BACKUP_DATABASE_URL` wins. |

## link

`fcp-link` still reads its file at startup, so until it moves to the store every change below takes a restart, whatever its mark says. The marks are what it will do once it has moved.


### `[health]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `health.bind_address` | string (address) | `127.0.0.1:8096` | node | restart: the socket is bound at startup | Bind address for `/health` and `/ready`. |

### `[link]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `link.cloud_ca` | string or none (path) |  |  | bootstrap | A CA to trust for the cloud's listeners, beside the system's. |
| `link.cloud_url` | string (url) | `""` |  | bootstrap | The cloud's enrollment listener, reached over TLS to enroll. |
| `link.enrollment_token` | string or none | secret |  | bootstrap | The one-time token, in the file or as `${NAME}` from the environment; needed only until the state directory holds a certificate. |
| `link.enrollment_token_file` | string or none (path) |  |  | bootstrap | A file holding the one-time token, in place of `enrollment_token`. |
| `link.heartbeat_interval_secs` | integer | `30` | service | live | Seconds between heartbeats until the cloud says otherwise. |
| `link.link_url` | string (url) | `""` |  | bootstrap | The cloud's link listener, reached under mutual TLS once enrolled: heartbeats, the change feed and records shipped up. |
| `link.request_timeout_secs` | integer | `10` | service | live | Seconds a request to the cloud may take. |
| `link.state_dir` | string (path) | `/var/lib/fcp/link` |  | bootstrap | Where enrollment's key, certificate and secret are kept, and the sync cursor. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `compact` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.node_id` | string | `link-01` |  | bootstrap | This link's id: its row on the Services page. |

### `[site]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `site.database_url` | string or none (url) | secret |  | bootstrap | The site's Postgres; without it the link carries no configuration. |
| `site.feed_wait_secs` | integer | `25` | service | live | Seconds the change feed is held open by the cloud before answering empty; the link asks again at once. |
| `site.file_roots` | list of string | `[]` | node | live | The directories holding the site's recordings and voicemail — what the link may send up, or remove, at the cloud's request. A path outside them is refused. Empty: no file leaves or goes. |
| `site.firmware_dir` | string or none (path) |  | node | live | Where the firmware images the tenant's targets name are kept, fetched from the cloud: the site admin's `[api.firmware] directory` (`docs/PROVISIONING.md` §11). Unset, the site's phones get no firmware. |
| `site.forward_events` | boolean | `true` | service | live | Forward the site's events (from its Redis stream) to the cloud, so the tenant's webhooks fire there. |
| `site.forward_logs` | boolean | `true` | service | live | Carry the site's services' warnings and errors to the cloud, so the platform sees a site's trouble on its Logs page (`docs/LOG_VIEWER.md` §5). Needs `redis_url`. |
| `site.heartbeat_ttl_secs` | integer | `15` | service | live | Seconds a site service's beacon is believed without a new one. |
| `site.max_connections` | integer | `4` | node | restart: the pool is sized when it is made | Connections to the site's Postgres the link may hold. |
| `site.push_token` | string or none | secret | service | live | What the site's call managers carry to the link's `/push` (their `[push.relay] token`), whose pushes the link sends up for the cloud to send (`docs/PUSH.md` §2.4). Unset, the link relays none. |
| `site.redis_url` | string or none (url) | secret |  | bootstrap | The site's Redis: its services' beacons and event stream. |
| `site.ship_batch` | integer | `200` | service | live | Records per batch sent up. |
| `site.ship_interval_secs` | integer | `5` | service | live | How often the site's records are looked at for shipping, when nothing was found to ship (`docs/HYBRID_CONTROL_PLANE.md` §3.3). |

### `[voicemail_email]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `voicemail_email.enabled` | boolean | `true` | service | restart: the mailer is started at startup | Send the site's voicemail email from this link. |
| `voicemail_email.files_at` | string or none (path) |  | node | live | ...and where this link reads it. Both unset, a message's path is read as it is. |
| `voicemail_email.files_from` | string or none (path) |  | node | live | The directory the call managers write messages under, as they name it (their `/app/data`)... |
| `voicemail_email.interval_secs` | integer | `2` | service | live | How often due emails are sent. |
| `voicemail_email.public_url` | string or none (url) |  | platform | live | Where people reach the site's admin, for the email's link and logo. |
| `voicemail_email.transcription_wait_secs` | integer | `60` | service | live | How long an email waits for the message's transcription. |

## sbc

`fcp-sbc` still reads its file at startup, so until it moves to the store every change below takes a restart, whatever its mark says. The marks are what it will do once it has moved.


### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart: membership is joined at startup | Join cluster membership through `redis_url`, so placement, drain and the call managers see this node. Off by default; the service beacon is written whenever `redis_url` is set. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | live | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | live | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.region` | string or none |  | node | live | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[core.admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.admission.drain_register_expiry_secs` | integer | `60` | service | live | The longest registration a draining node grants, in seconds (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): a device comes back soon and is placed on a node that is serving. Zero keeps the expiry the device asked for. Default: 60. |
| `core.admission.include_retry_after` | boolean | `true` |  | never read: a refusal always carries `Retry-After: retry_after_secs` | Whether a 503 carries `Retry-After`. |
| `core.admission.max_concurrent_calls` | integer | `1000` | node | live | Calls this node may carry at once. `0` is no limit. Default: 1000. |
| `core.admission.max_concurrent_registrations` | integer | `5000` | node | live | Registrations this node may hold. `0` is no limit. Default: 5000. |
| `core.admission.max_cps` | integer | `100` | node | live | Calls this node may start in one second; over it, a call is refused 503. `0` is no limit. Default: 100. |
| `core.admission.max_register_cps_per_aor` | integer | `0` | service | live | REGISTERs a second for one AOR, across addresses (`0`, the default: no limit). |
| `core.admission.max_register_cps_per_source` | integer | `0` | service | live | REGISTERs a second from one source address (`0`, the default: no limit). Every REGISTER counts, and a challenged registration is two of them, so `n` admits `n / 2` registrations a second from one address. |
| `core.admission.overload_action` | one of Reject, Queue | `Reject` | service | live | What a call over the limits gets: `Reject` (the default) refuses it 503; `Queue` holds it up to `queue_timeout_secs` for room, at most `queue_max_size` calls at once. |

### `[core.admission.per_trunk_cps[]]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.admission.per_trunk_cps[].max_cps` | integer |  | node | live | Calls a second this node may start on that trunk; over it, a call is refused 503. |
| `core.admission.per_trunk_cps[].trunk_name` | string |  | node | live | The trunk this limit applies to, by name. |

### `[core.admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.admission.queue_max_size` | integer | `100` | service | live | Calls held at once when `overload_action` is `Queue` (1 to 10,000); one more is refused 503. Default: 100. |
| `core.admission.queue_timeout_secs` | integer | `10` | service | live | Seconds a held call waits for room when `overload_action` is `Queue` before it is refused 503 (1 to 60). Default: 10. |
| `core.admission.retry_after_secs` | integer | `5` | service | live | Seconds put in `Retry-After` when a call or registration is refused for load (1 to 3600). Default: 5. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.cloud_edge_uri` | string or none (uri) |  | platform | live | The cloud's edge (its SBC) as a SIP URI, at a call manager of the cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a hybrid site serves is sent there. Unset, such a call is rung here, where nothing answers it. |
| `core.b2bua.conference_migration` | boolean | `true` | service | live | When a conference node drains, carry out the REFER it sends on a conference call: a new leg to the node it names, the caller re-INVITEd, the old leg dropped. Off, the REFER is refused 603 and the caller is hung up when the node finishes draining. On by default. |
| `core.b2bua.conference_node_capacity` | integer | `0` | service | live | Participants one conference node hosts for a room before new joiners are placed on another node (cascaded mixing); read by the call manager with cluster membership. `0`, the default, keeps every room on one node. |
| `core.b2bua.conference_server_uri` | string or none (uri) |  | platform | live | SIP URI of the conference server a call to a meeting's room number is sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is reached only through cluster placement. |
| `core.b2bua.conference_webinar_stage_share` | integer | `50` | service | live | Percent of `conference_node_capacity` a webinar's stage node takes of its attendees before the rest go to edge nodes (`docs/WEBINARS.md` §2.7). Default: 50. |

### `[core.b2bua.forking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.forking.deduplicate_provisionals` | boolean | `true` | service | live | Relay one of each provisional response (such as 180 Ringing) from forked legs, not one per leg. On by default. |
| `core.b2bua.forking.early_media_policy` | one of FirstOnly, None | `FirstOnly` | service | live | Early media from forked legs: `FirstOnly` (the default) relays the first leg's; `None` relays none. |
| `core.b2bua.forking.max_parallel_legs` | integer | `10` | service | live | The most legs one call rings at once. Default: 10. |
| `core.b2bua.forking.mode` | one of Single, Parallel, Sequential | `Single` |  | never read: ring groups and hunt groups choose their own forking | Forking mode: `Single`, `Parallel` or `Sequential`. |
| `core.b2bua.forking.propagate_cancel` | boolean | `true` |  | never read: the other legs are always cancelled | CANCEL the other legs when one answers. |
| `core.b2bua.forking.timeout` | integer | `30` | service | live | Seconds to wait for any leg to answer before giving up, unless the call sets its own. Default: 30. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.insert_record_route` | boolean | `true` |  | never read: Record-Route is added to a response whenever it lacks one | Whether to insert Record-Route headers. |
| `core.b2bua.max_extension_digits` | integer | `6` | service | live | The longest dialed string, in digits, taken as an extension; a longer all-digit string is normalized to E.164 as a phone number. Default: 6. |
| `core.b2bua.max_forwards` | integer | `70` |  | never read: requests always carry Max-Forwards: 70 | Max-Forwards for outbound requests (RFC 3261 §8.1.1.6). |

### `[core.b2bua.media_anchoring]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.media_anchoring.anchor_for_dtmf` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when DTMF must be heard, in `Conditional` mode. |
| `core.b2bua.media_anchoring.anchor_for_nat` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when NAT is detected, in `Conditional` mode. |
| `core.b2bua.media_anchoring.anchor_for_recording` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the call is recorded, in `Conditional` mode. |
| `core.b2bua.media_anchoring.anchor_for_transcoding` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the legs share no codec, in `Conditional` mode. |
| `core.b2bua.media_anchoring.mode` | one of Never, Always, Conditional | `Conditional` | service | live | `Always` relays every call's media through this node (the SBC's default); `Never` never does, so its calls cannot be recorded here; `Conditional` (the plain default) decides per call. |
| `core.b2bua.media_anchoring.rewrite_sdp_connection` | boolean | `true` |  | never read: an anchored call's SDP is always rewritten | Rewrite SDP's c= line to the relay. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.relay_provisional_responses` | boolean | `true` |  | never read: provisional responses are always relayed | Whether to relay provisional (1xx) responses to the caller. |

### `[core.b2bua.session_timer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.session_timer.enabled` | boolean | `false` | service | live | Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`) even when neither side asked for them, so a call whose far end vanished is ended. Off in the plain defaults; on in the SBC's. |
| `core.b2bua.session_timer.min_se_secs` | integer | `90` | service | live | The shortest session interval accepted, in seconds (90 to 7200): a request asking for less is answered 422 with this as `Min-SE`. Default: 90. |
| `core.b2bua.session_timer.session_expires_secs` | integer | `1800` | service | live | The session interval in seconds the node answers with when the caller asks for none or a longer one (90 to 86,400). Default: 1800. |

### `[core.b2bua.topology_hiding]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.topology_hiding.custom_user_agent` | string or none |  | service | live | A Server header put in their place when `hide_user_agent` is on. Unset, none. |
| `core.b2bua.topology_hiding.hide_contact` | boolean | `false` | service | live | Replace a relayed Contact with one naming `local_domain`. |
| `core.b2bua.topology_hiding.hide_record_route` | boolean | `false` | service | live | Replace relayed Record-Route headers with one naming `local_domain`. |
| `core.b2bua.topology_hiding.hide_user_agent` | boolean | `false` | service | live | Remove User-Agent and Server from relayed responses. |
| `core.b2bua.topology_hiding.hide_via` | boolean | `false` | service | live | Keep only the top Via in relayed responses. |
| `core.b2bua.topology_hiding.local_domain` | string or none |  | service | live | The domain the rewritten headers name, e.g. `sbc.example.com`. Unset, the node's own SIP address. |
| `core.b2bua.topology_hiding.mode` | one of None, Partial, Full | `None` | service | live | How much is hidden: `None` (the plain default; nothing below applies), `Partial` or `Full` (the SBC's default). Either of the last two applies the switches below. |

### `[core.b2bua.transfer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.transfer.cleanup_on_failure` | boolean | `true` |  | never read: nothing in the code reads it | Clean up the original dialog when a transfer fails. |
| `core.b2bua.transfer.execute` | boolean | `true` | service | live | The node carries out a phone's REFER itself (dials the target, moves the transferred party onto the new leg, parks it for a park code) instead of relaying it to the far phone (`docs/ENTERPRISE_CALLING.md` §3.2). On by default. |
| `core.b2bua.transfer.loop_detection` | boolean | `true` |  | never read: nothing in the code reads it | Detect transfer loops. |
| `core.b2bua.transfer.max_transfer_depth` | integer | `5` |  | never read: range-checked, but chained transfers are never counted | The deepest chain of transfers. |
| `core.b2bua.transfer.policy` | one of Allow, Deny, BlindOnly, AttendedOnly | `Allow` | service | live | Which transfers are allowed: `Allow` (the default), `Deny`, `BlindOnly` or `AttendedOnly`. A REFER refused here is answered 403. |
| `core.b2bua.transfer.rate_limit_per_dialog` | integer | `3` | service | live | REFERs one dialog may send within the node's rate window (one second unless set) before it is answered 429. Must be above zero unless `policy` is `Deny`. Default: 3 (5 at the SBC). |
| `core.b2bua.transfer.send_notify_progress` | boolean | `true` |  | never read: nothing in the code reads it | Send NOTIFY with the transfer's progress. |
| `core.b2bua.transfer.validate_refer_to` | boolean | `true` |  | never read: nothing in the code reads it | Check the Refer-To URI before forwarding. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.voicemail_server_uri` | string or none (uri) |  | platform | live | SIP URI of the voicemail server a call forwarded to voicemail is sent to, e.g. `sip:vm@voicemail.local`; only its host is used, with the mailbox as the user part. Unset, a call forwarded to voicemail cannot be placed. |

### `[core]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | live | The tenant a call or registration is taken to be in when it cannot be resolved to a named one. Default: the nil tenant. |

### `[core.e911]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.e911.trusted_edges` | list of string | `[]` | service | live | Edges whose `X-FCP-Caller-*` and `X-FCP-Client-Address` headers are believed: addresses or CIDR ranges. Empty, none are. |
| `core.e911.vouch_client_address` | boolean | `false` | service | live | Tell the next hop (the call manager) where each caller is, as `X-FCP-Client-Address`. An SBC that fronts phones should: without it the call manager sees only the SBC's own address, and a device that moves cannot be placed by network. Off by default. |

### `[core]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.external_domain` | string | `""` | service | live | The SBC's SIP domain: the realm sites' links register under and the domain the registrar serves. Required; the configuration is reported invalid when empty. |

### `[core.header_manipulation]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.header_manipulation.enabled` | boolean | `false` | service | live | Apply the header manipulation rules. Off by default. |
| `core.header_manipulation.rules` | records | `[]` |  | content: a `header_rules` table named by trunks (§2.9, C9) | The rules: which messages each matches, and what it adds, replaces, rewrites or removes. |

### `[core.lcr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.lcr.enabled` | boolean | `false` | service | live | Route outbound calls by cost: the routes below, longest prefix first, cheapest trunk first. Off, trunks are chosen by their priority and weight. |
| `core.lcr.load_balance_strategy` | one of LeastCost, RoundRobin, WeightedRandom, LeastConnections | `LeastCost` | service | live | How trunks of equal cost are chosen between: `LeastCost` (the default, ties broken by priority then weight), `RoundRobin`, `WeightedRandom` or `LeastConnections`. |
| `core.lcr.max_failover_attempts` | integer | `2` | service | live | Further trunks tried when one fails a call. `0` uses only the first. Default: 2. |
| `core.lcr.min_asr` | number | `0.0` | service | live | The lowest answer rate (0.0 to 1.0) a trunk may have and still be chosen. 0.0, the default, is no minimum. |
| `core.lcr.quality_window_secs` | integer | `3600` | service | live | Seconds of history each trunk's answer rate is measured over. Default: 3600. |
| `core.lcr.routes` | records | `[]` |  | content: `lcr_routes`, with platform rows (§2.9, C9) | Destination prefixes, each with a trunk and its cost per minute. |

### `[core.metrics]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.metrics.enabled` | boolean | `true` |  | never read: metrics are always collected | Whether metrics are collected. |
| `core.metrics.max_source_ip_entries` | integer | `10000` |  | never read: the runtime metrics are built without per-address tracking | The most source addresses counted. |
| `core.metrics.per_source_ip_metrics` | boolean | `false` |  | never read: the runtime metrics are built without per-address tracking | Count calls and rejections per source address. |
| `core.metrics.per_trunk_metrics` | boolean | `true` | service | live | Track each trunk's answer rate, call length and post-dial delay, which LCR's `min_asr` and the trunk views use. On by default; LCR turns it on whatever this says. |
| `core.metrics.snapshot_interval_secs` | integer | `60` | service | live | Seconds between snapshots of the SBC's counters (calls a second, calls, registrations) on its admin API (5 to 3600). Default: 60. |

### `[core.nat]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.nat.enable_dtmf` | boolean | `false` | service | live | Detect and relay DTMF (RFC 2833 and in-band) in the relay. Off by default. |
| `core.nat.enable_srtp` | boolean | `false` |  | never read: only logged: SRTP is used when an offer carries `a=crypto` | Encrypt relayed media with SRTP. |
| `core.nat.enable_transcoding` | boolean | `false` | service | live | Convert between codecs when the two legs share none, in the relay. Off by default. |
| `core.nat.enabled` | boolean | `true` | service | restart: the media relay is built at startup | Relay media through this SBC (with `rewrite_sdp`) and write `external_ip` into SDP. On by default. |
| `core.nat.external_ip` | string or none |  | node | live | The public address written into SDP when `enabled`. Unset or empty, the address the node finds for itself. |
| `core.nat.force_rport` | boolean | `true` |  | never read: nothing in the code reads it | Add `rport` to Via (RFC 3581). |
| `core.nat.rewrite_sdp` | boolean | `true` | service | restart: the media relay is built at startup | Rewrite SDP to send media through this SBC; needs `enabled`. Off, media flows between the endpoints. On by default. |
| `core.nat.rtp_port_end` | integer | `20000` | node | restart: the RTP port range is allocated at startup | Last UDP port of the media relay's range, inclusive. Default: 20000. |
| `core.nat.rtp_port_start` | integer | `10000` | node | restart: the RTP port range is allocated at startup | First UDP port of the media relay's range. Default: 10000. |
| `core.nat.stun_servers` | list of table | `[]` |  | never read: passed to the media layer, which never uses them | STUN servers for finding the public address. |
| `core.nat.turn_servers` | list of table | `[]` |  | never read: passed to the media layer, which never uses them; the credentials are not passed at all | TURN servers for relayed media, with their credentials. |
| `core.nat.xdp_enabled` | boolean | `false` |  | never read: the media layer the SBC builds does not use XDP | Forward RTP in the kernel with XDP. |
| `core.nat.xdp_interface` | string | `eth0` |  | never read: the media layer the SBC builds does not use XDP | The interface XDP attaches to. |
| `core.nat.xdp_mode` | string | `generic` |  | never read: the media layer the SBC builds does not use XDP | XDP's mode: `native` or `generic`. |

### `[core.rate_limit]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.rate_limit.enabled` | boolean | `true` | service | live | Apply the per-address limits under `per_ip`. Off, nothing is rate limited here (`security.max_messages_per_source` still applies). |
| `core.rate_limit.global` | table | (see the description) |  | never read: no aggregate limiter is built; `admission.max_cps` caps calls across sources | An aggregate limit across all sources. |
| `core.rate_limit.idle_cleanup_secs` | integer | `300` | service | live | Seconds after which an address that has sent nothing is forgotten by the limiters. |

### `[core.rate_limit.per_ip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.rate_limit.per_ip.auth_attempts` | table |  |  | never read: failed authentication is limited by `security.max_auth_failures_per_source` | Failed authentication retries from one source address. |

### `[core.rate_limit.per_ip.invite]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.rate_limit.per_ip.invite.burst_capacity` | integer or none |  | service | live | Requests allowed above the steady rate before throttling starts (at most 10,000). Unset, no burst. |
| `core.rate_limit.per_ip.invite.enabled` | boolean |  | service | live | Whether this limit is applied. |
| `core.rate_limit.per_ip.invite.max_requests` | integer |  | service | live | Requests one source address may send in `window_secs`; over it, it is answered 429. |
| `core.rate_limit.per_ip.invite.window_secs` | integer |  | service | live | The window `max_requests` is counted over, in seconds (1 to 86,400). |

### `[core.rate_limit.per_ip.options]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.rate_limit.per_ip.options.burst_capacity` | integer or none |  | service | live | Requests allowed above the steady rate before throttling starts (at most 10,000). Unset, no burst. |
| `core.rate_limit.per_ip.options.enabled` | boolean |  | service | live | Whether this limit is applied. |
| `core.rate_limit.per_ip.options.max_requests` | integer |  | service | live | Requests one source address may send in `window_secs`; over it, it is answered 429. |
| `core.rate_limit.per_ip.options.window_secs` | integer |  | service | live | The window `max_requests` is counted over, in seconds (1 to 86,400). |

### `[core.rate_limit.per_ip.register]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.rate_limit.per_ip.register.burst_capacity` | integer or none |  | service | live | Requests allowed above the steady rate before throttling starts (at most 10,000). Unset, no burst. |
| `core.rate_limit.per_ip.register.enabled` | boolean |  | service | live | Whether this limit is applied. |
| `core.rate_limit.per_ip.register.max_requests` | integer |  | service | live | Requests one source address may send in `window_secs`; over it, it is answered 429. |
| `core.rate_limit.per_ip.register.window_secs` | integer |  | service | live | The window `max_requests` is counted over, in seconds (1 to 86,400). |

### `[core.security]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.security.auth_block_secs` | integer | `900` | service | live | How long a source that failed authentication too often is blocked, in seconds (1 to 86,400). |
| `core.security.block_suspicious_uris` | boolean | `true` |  | never read: no URI is inspected for suspicious patterns | Block requests whose URIs look like path traversal and the like. |
| `core.security.malformed_sip_policy` | one of Drop, Reject, LogAndDrop | `LogAndDrop` | service | live | What a message that is not well-formed SIP gets: `Drop`, `Reject` (400 Bad Request) or `LogAndDrop` (the default). |
| `core.security.max_auth_failures_per_source` | integer | `20` | service | live | Failed digest authentications from one source address within a minute before it is blocked for `auth_block_secs`: nothing from it is read until the block ends. Only wrong credentials answering a challenge this node issued count, and never from a source exempt from `max_messages_per_source`. `0` blocks nobody (`docs/EDGE_SECURITY.md` §2.8). |
| `core.security.max_headers` | integer | `100` |  | never read: range-checked, but no header count is ever compared with it | The most headers one message may carry. |
| `core.security.max_message_size` | integer | `65536` | service | live | The largest SIP message accepted, in bytes (1 to 1,048,576); a larger one is answered 513. Default: 65536. |
| `core.security.max_messages_per_source` | integer | `200` | service | live | Messages a second one source address may send the SBC's SIP ports (UDP packets, TCP/TLS/WebSocket frames), dropped unread over it; `0` is no limit. Exempt: `trusted_sources`, `[core.e911] trusted_edges`, every trunk's inbound sources and live cluster members — a carrier or the core behind the SBC passes this rate with ordinary load. Under it, `[core.rate_limit]` counts requests. |
| `core.security.max_tracked_sources` | integer | `100000` |  | never read: range-checked, but nothing is sized by it | The most source addresses tracked for limits. |
| `core.security.max_uri_length` | integer | `2048` |  | never read: range-checked, but no URI length is ever compared with it | The longest URI accepted, in bytes. |
| `core.security.media_acl` | any |  |  | never read: checked, but no media is filtered by address | A separate address list for media. |
| `core.security.signaling_acl` | records | `{"default_action":"Allow","rules":[]}` |  | content: `sip_source_rules`, sign-in security's allow and deny rules (§2.9, C9) | Addresses and ranges allowed or denied at the SIP ports, first match wins, and the action when none matches. |
| `core.security.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`. |
| `core.security.validate_source_ip` | boolean | `true` |  | never read: the source address is never compared with Via or Contact | Check that a message's source address matches its Via and Contact. |

### `[core.siprec]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.siprec.include_metadata` | boolean | `true` |  | never read: the SIPREC metadata is always sent | Include call metadata in SIPREC sessions. |
| `core.siprec.local_capture_enabled` | boolean | `false` | service | live | Also record calls the policy selects to files on this node, through the media relay. Off by default. |
| `core.siprec.policy` | one of None, All, Selective | `None` | service | live | Which calls are recorded: `None` (the default), `All`, or `Selective` by `rules`. |
| `core.siprec.recording_dir` | string (path) | `./recordings` | node | live | Where local recordings are written. Default: `./recordings`. |
| `core.siprec.recording_format` | string | `wav` | service | live | Format of local recordings: `wav` (the default) or `opus`. |
| `core.siprec.rules` | records | `[]` |  | content: a `siprec` table (§2.9, C9) | Which calls are recorded when `policy` is `Selective`: by caller, callee, trunk and direction. |
| `core.siprec.servers` | records | `[]` |  | content: a `siprec` table (§2.9, C9) | The SIPREC recording servers calls are sent to, by priority. |

### `[core.stir_shaken]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.stir_shaken.cert_cache_max_entries` | integer | `1000` | service | live | The most callers' certificates kept (1 to 100,000). Default: 1000. |
| `core.stir_shaken.cert_cache_ttl_secs` | integer | `3600` | service | live | Seconds a fetched caller's certificate is kept before it is fetched again (1 to 86,400). Default: 3600. |
| `core.stir_shaken.cert_fetch_timeout_secs` | integer | `5` | service | live | Seconds to wait for a caller's certificate before verification fails (1 to 30). Default: 5. |
| `core.stir_shaken.enabled` | boolean | `false` | service | live | Verify the Identity header of calls from trunks that ask for it, and sign outbound calls when a signing key is set. Off by default. |
| `core.stir_shaken.signing_cert_path` | string or none |  |  | never read: the certificate is published at `signing_cert_url`; the file is never read | PEM X.509 certificate for signing. |
| `core.stir_shaken.signing_cert_url` | string or none (url) |  | service | live | HTTPS URL where the signing certificate is published, put in each PASSporT as `x5u`; set with `signing_key_path`. |
| `core.stir_shaken.signing_key_path` | string or none (path) |  | node | live | PEM ECDSA P-256 private key outbound calls are signed with; set with `signing_cert_url`. Unset, nothing is signed. |

### `[core.storage.cdr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.storage.cdr.dead_letter_days` | integer | `30` | service | live | Days the spool keeps records nothing could store before removing them, since they may name people an erasure has to reach. Default: 30. |
| `core.storage.cdr.fsync_interval_ms` | integer | `100` | service | live | Milliseconds between syncs of the open spool segment to disk. Default: 100. |
| `core.storage.cdr.segment_bytes` | integer | `16777216` | service | live | Bytes a spool segment holds before a new one is started. Default: 16 MiB. |
| `core.storage.cdr.ship_batch` | integer | `200` | service | live | Records shipped per batch. Default: 200. |
| `core.storage.cdr.sink` | one of local, stream | `local` | service | restart: the shipper is started at startup | Where records ship: `local` (the default), the node's own database; `stream`, the Redis stream an `fcp-jobs` processor reads, which needs `spool_dir`. |
| `core.storage.cdr.spool_dir` | string or none (path) |  | node | restart: the spool is opened at startup | Where records are spooled before they ship. Unset, records go straight to the processor on a task each and are lost if it refuses them; set it on any node whose records matter. |

### `[core.storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.storage.database_url` | string (url) | secret |  | bootstrap | The PostgreSQL database, when `enabled`. Default: `postgresql://localhost/fcp`. |
| `core.storage.enabled` | boolean | `false` |  | bootstrap | Use the database: CDRs are stored or shipped, and trunks and the shared sections are read from it. Off (the default), the SBC runs on its file alone and keeps no records. |
| `core.storage.max_replica_lag_secs` | integer | `5` | service | live | Replication lag in seconds beyond which reads go back to the primary; also the read-after-write window. Default: 5. |
| `core.storage.read_replica_url` | string or none (url) | secret |  | bootstrap | A streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. Unset, every read goes to the primary (`docs/MULTI_REGION.md`). |

### `[core]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.tls_bind` | string or none (address) |  | node | restart: the socket is bound at startup | Address SIP over TLS listens on, e.g. `0.0.0.0:5061`. Unset, no TLS listener. `--tls-bind` wins over it. |
| `core.tls_cert` | string or none (path) |  | node | restart: the listener's TLS identity is loaded at startup | PEM certificate chain the TLS and WSS listeners present. `--tls-cert` wins over it. |
| `core.tls_key` | string or none (path) |  | node | restart: the listener's TLS identity is loaded at startup | PEM private key for `tls_cert`. `--tls-key` wins over it. |
| `core.transports` | list of one of Udp, Tcp, Tls, Ws, Wss | `["Udp","Tcp"]` |  | never read: UDP and TCP are always served on `--bind`; TLS, WS and WSS by their own binds | Transports the SBC was to enable. Only checked to be non-empty. |
| `core.trunks` | records | `[]` |  | content: platform trunks, the `trunks` table (§2.9, C9) | The carriers' trunks this SBC routes to and takes calls from. |
| `core.ws_bind` | string or none (address) |  | node | restart: the socket is bound at startup | Address SIP over WebSocket listens on, e.g. `0.0.0.0:5080`. Unset, no WS listener. `--ws-bind` wins over it. |
| `core.wss_bind` | string or none (address) |  | node | restart: the socket is bound at startup | Address SIP over secure WebSocket listens on, e.g. `0.0.0.0:5081`; needs `tls_cert` and `tls_key`. Unset, no WSS listener. `--wss-bind` wins over it. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis: cluster membership, the service beacon that lists this node on the Services page, and the sign-in security blocks shared across nodes. Unset, the node is neither a member nor listed. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.drain_wait_secs` | integer | `0` | service | live | Seconds a drain waits for the calls this node is carrying before it ends what is left with a BYE that says why. Zero — the default — is what the SBC always did: it stops where it stands. |
| `service.node_id` | string | `sbc-<random UUID>` |  | bootstrap | This node's id: in cluster membership, in the drain's events, on the calls it carries and on the trunks it registers — one id, the same everywhere (`docs/DEPLOYMENT_GAPS.md` §1.2). `sbc-<uuid>`, fresh per run, when unset. |

## call-manager

`fcp-call-manager` still reads its file at startup, so until it moves to the store every change below takes a restart, whatever its mark says. The marks are what it will do once it has moved.


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live | Seconds to put in `Retry-After` when refusing. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.cloud_edge_uri` | string or none (uri) |  | platform | live | The cloud's edge (its SBC) as a SIP URI, at a call manager of the cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a hybrid site serves is sent there. Unset, such a call is rung here, where nothing answers it. |
| `b2bua.conference_migration` | boolean | `true` | service | live | When a conference node drains, carry out the REFER it sends on a conference call: a new leg to the node it names, the caller re-INVITEd, the old leg dropped. Off, the REFER is refused 603 and the caller is hung up when the node finishes draining. On by default. |
| `b2bua.conference_node_capacity` | integer | `0` | service | live | Participants one conference node hosts for a room before new joiners are placed on another node (cascaded mixing); read by the call manager with cluster membership. `0`, the default, keeps every room on one node. |
| `b2bua.conference_server_uri` | string or none (uri) |  | platform | live | SIP URI of the conference server a call to a meeting's room number is sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is reached only through cluster placement. |
| `b2bua.conference_webinar_stage_share` | integer | `50` | service | live | Percent of `conference_node_capacity` a webinar's stage node takes of its attendees before the rest go to edge nodes (`docs/WEBINARS.md` §2.7). Default: 50. |

### `[b2bua.forking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.forking.deduplicate_provisionals` | boolean | `true` | service | live | Relay one of each provisional response (such as 180 Ringing) from forked legs, not one per leg. On by default. |
| `b2bua.forking.early_media_policy` | one of FirstOnly, None | `FirstOnly` | service | live | Early media from forked legs: `FirstOnly` (the default) relays the first leg's; `None` relays none. |
| `b2bua.forking.max_parallel_legs` | integer | `10` | service | live | The most legs one call rings at once. Default: 10. |
| `b2bua.forking.mode` | one of Single, Parallel, Sequential | `Single` |  | never read: ring groups and hunt groups choose their own forking | Forking mode: `Single`, `Parallel` or `Sequential`. |
| `b2bua.forking.propagate_cancel` | boolean | `true` |  | never read: the other legs are always cancelled | CANCEL the other legs when one answers. |
| `b2bua.forking.timeout` | integer | `30` | service | live | Seconds to wait for any leg to answer before giving up, unless the call sets its own. Default: 30. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.insert_record_route` | boolean | `true` |  | never read: Record-Route is added to a response whenever it lacks one | Whether to insert Record-Route headers. |
| `b2bua.max_extension_digits` | integer | `6` | service | live | The longest dialed string, in digits, taken as an extension; a longer all-digit string is normalized to E.164 as a phone number. Default: 6. |
| `b2bua.max_forwards` | integer | `70` |  | never read: requests always carry Max-Forwards: 70 | Max-Forwards for outbound requests (RFC 3261 §8.1.1.6). |

### `[b2bua.media_anchoring]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.media_anchoring.anchor_for_dtmf` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when DTMF must be heard, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_nat` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when NAT is detected, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_recording` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the call is recorded, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_transcoding` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the legs share no codec, in `Conditional` mode. |
| `b2bua.media_anchoring.mode` | one of Never, Always, Conditional | `Conditional` | service | live | `Always` relays every call's media through this node (the SBC's default); `Never` never does, so its calls cannot be recorded here; `Conditional` (the plain default) decides per call. |
| `b2bua.media_anchoring.rewrite_sdp_connection` | boolean | `true` |  | never read: an anchored call's SDP is always rewritten | Rewrite SDP's c= line to the relay. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.relay_provisional_responses` | boolean | `true` |  | never read: provisional responses are always relayed | Whether to relay provisional (1xx) responses to the caller. |

### `[b2bua.session_timer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.session_timer.enabled` | boolean | `false` | service | live | Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`) even when neither side asked for them, so a call whose far end vanished is ended. Off in the plain defaults; on in the SBC's. |
| `b2bua.session_timer.min_se_secs` | integer | `90` | service | live | The shortest session interval accepted, in seconds (90 to 7200): a request asking for less is answered 422 with this as `Min-SE`. Default: 90. |
| `b2bua.session_timer.session_expires_secs` | integer | `1800` | service | live | The session interval in seconds the node answers with when the caller asks for none or a longer one (90 to 86,400). Default: 1800. |

### `[b2bua.topology_hiding]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.topology_hiding.custom_user_agent` | string or none |  | service | live | A Server header put in their place when `hide_user_agent` is on. Unset, none. |
| `b2bua.topology_hiding.hide_contact` | boolean | `false` | service | live | Replace a relayed Contact with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_record_route` | boolean | `false` | service | live | Replace relayed Record-Route headers with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_user_agent` | boolean | `false` | service | live | Remove User-Agent and Server from relayed responses. |
| `b2bua.topology_hiding.hide_via` | boolean | `false` | service | live | Keep only the top Via in relayed responses. |
| `b2bua.topology_hiding.local_domain` | string or none |  | service | live | The domain the rewritten headers name, e.g. `sbc.example.com`. Unset, the node's own SIP address. |
| `b2bua.topology_hiding.mode` | one of None, Partial, Full | `None` | service | live | How much is hidden: `None` (the plain default; nothing below applies), `Partial` or `Full` (the SBC's default). Either of the last two applies the switches below. |

### `[b2bua.transfer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.transfer.cleanup_on_failure` | boolean | `true` |  | never read: nothing in the code reads it | Clean up the original dialog when a transfer fails. |
| `b2bua.transfer.execute` | boolean | `true` | service | live | The node carries out a phone's REFER itself (dials the target, moves the transferred party onto the new leg, parks it for a park code) instead of relaying it to the far phone (`docs/ENTERPRISE_CALLING.md` §3.2). On by default. |
| `b2bua.transfer.loop_detection` | boolean | `true` |  | never read: nothing in the code reads it | Detect transfer loops. |
| `b2bua.transfer.max_transfer_depth` | integer | `5` |  | never read: range-checked, but chained transfers are never counted | The deepest chain of transfers. |
| `b2bua.transfer.policy` | one of Allow, Deny, BlindOnly, AttendedOnly | `Allow` | service | live | Which transfers are allowed: `Allow` (the default), `Deny`, `BlindOnly` or `AttendedOnly`. A REFER refused here is answered 403. |
| `b2bua.transfer.rate_limit_per_dialog` | integer | `3` | service | live | REFERs one dialog may send within the node's rate window (one second unless set) before it is answered 429. Must be above zero unless `policy` is `Deny`. Default: 3 (5 at the SBC). |
| `b2bua.transfer.send_notify_progress` | boolean | `true` |  | never read: nothing in the code reads it | Send NOTIFY with the transfer's progress. |
| `b2bua.transfer.validate_refer_to` | boolean | `true` |  | never read: nothing in the code reads it | Check the Refer-To URI before forwarding. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.voicemail_server_uri` | string or none (uri) |  | platform | live | SIP URI of the voicemail server a call forwarded to voicemail is sent to, e.g. `sip:vm@voicemail.local`; only its host is used, with the mailbox as the user part. Unset, a call forwarded to voicemail cannot be placed. |

### `[calls]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `calls.call_timeout_seconds` | integer | `60` |  | never read: no call is timed by it | Seconds a call was to ring before a 408; never read. |
| `calls.enable_refer` | boolean | `true` |  | never read: REFER is handled as `[b2bua.transfer]` says | Whether REFER was to be accepted; never read. |
| `calls.enable_sdp` | boolean | `true` | service | live | Let the node build an audio SDP of its own for the answers it makes when the media engine has none to give. Off, it falls back to a bare SDP or none. |
| `calls.max_concurrent_calls` | integer or none |  | service | live | Maximum concurrent calls. Until v0.25.207 this was parsed and never enforced; a node that sets it now means it, and the limit is read as `[admission] max_concurrent_calls`. Unset is no limit. |

### `[cdr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr.dead_letter_days` | integer | `30` | service | live | Days the spool keeps records nothing could store before removing them, since they may name people an erasure has to reach. Default: 30. |
| `cdr.fsync_interval_ms` | integer | `100` | service | live | Milliseconds between syncs of the open spool segment to disk. Default: 100. |
| `cdr.segment_bytes` | integer | `16777216` | service | live | Bytes a spool segment holds before a new one is started. Default: 16 MiB. |
| `cdr.ship_batch` | integer | `200` | service | live | Records shipped per batch. Default: 200. |
| `cdr.sink` | one of local, stream | `local` | service | restart: the shipper is started at startup | Where records ship: `local` (the default), the node's own database; `stream`, the Redis stream an `fcp-jobs` processor reads, which needs `spool_dir`. |
| `cdr.spool_dir` | string or none (path) |  | node | restart: the spool is opened at startup | Where records are spooled before they ship. Unset, records go straight to the processor on a task each and are lost if it refuses them; set it on any node whose records matter. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.call_ttl_secs` | integer | `7200` | service | live | Seconds the cluster remembers which node holds a call, at most. Default: 7200 (two hours). |
| `cluster.enabled` | boolean | `false` | service | restart: membership is joined at startup | Join cluster membership through `[storage] redis_url`, so placement, drain, leases and the other nodes see this one. Off by default. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | live | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | live | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.lease_settle_secs` | integer | `5` | service | live | Seconds between the ticks that give back the leases of calls that have ended and push out the expiry of the ones still up. |
| `cluster.lease_tenant_calls` | boolean | `true` | service | restart: how calls are counted is chosen at startup | Count each tenant's concurrent calls across the cluster, by a lease per call in Redis, rather than on this node alone (`docs/CAPACITY_AND_SURVIVABILITY.md` §7). A tenant's `max_concurrent_calls` is a contract with the platform, so this is on wherever there is a cluster to count across; turning it off leaves the per-node count phase 1 shipped. Redis being unreachable falls back to that count by itself. |
| `cluster.lease_trunk_channels` | boolean | `true` | service | restart: how calls are counted is chosen at startup | Count each trunk's channels across the cluster, rather than on this node alone (`docs/CAPACITY_AND_SURVIVABILITY.md` §7). A carrier sells channels to the platform; counted per node, a two-node cluster offers a trunk twice them. Redis being unreachable falls back to the per-node count by itself. |
| `cluster.lease_ttl_secs` | integer | `60` | service | live | Seconds a call's leases stand without their node refreshing them: the tenant's and the trunk's places, a user's call (call waiting, `max_calls`) and a shared line's appearance. A node killed mid-call cannot give its leases back, so this is how long its calls go on counting — a user who takes one call at a time is busy for it (`docs/DEEP_TESTING.md` D5). Each is refreshed every quarter of it. Default: 60. |
| `cluster.redis_circuit_breaker_cooldown_secs` | integer | `30` | service | live | Seconds the node leaves Redis alone after too many failures before it tries once more. |
| `cluster.redis_circuit_breaker_threshold` | integer | `5` | service | live | Redis failures in a row after which the node stops asking Redis for `redis_circuit_breaker_cooldown_secs` (with `enabled`). |
| `cluster.region` | string or none |  | node | live | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[e911]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `e911.trusted_edges` | list of string | `[]` | service | live | The edges — a WebRTC gateway, an SBC — whose `X-FCP-Caller-Tenant` and `X-FCP-Caller-User` headers name the tenant user a call is placed for, as addresses or CIDR ranges. From any other peer those headers are ignored. Empty trusts no one. |
| `e911.vouch_client_address` | boolean | `false` | service | live | Tell the next hop where each caller is (`X-FCP-Client-Address`). A node that stands in front of phones — an SBC — sets this; a call manager behind one does not. |

### `[events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `events.auth_token` | string or none | secret | platform | live | Bearer token for `server_url`. |
| `events.redis_channel` | string or none |  |  | never read: refused at startup: the call manager publishes to `fcp:events` | Not a setting. The call manager publishes to `fcp:events` and `fcp:event_stream`, and the events server and `fcp-jobs` read those names from their own `fcp:` prefix; this key was parsed and never read, so a value here is refused at startup (`docs/DEPLOYMENT_GAPS.md` §1.5). |
| `events.redis_stream_key` | string or none |  |  | never read: refused at startup: the call manager publishes to `fcp:event_stream` | Not a setting; see `redis_channel`. |
| `events.server_url` | string or none (url) |  | platform | live | The events server's ingest endpoint, e.g. `http://fcp-events-server:8081/ingest`: the node posts its events there when `use_redis` is off. |
| `events.use_redis` | boolean | `false` | service | restart: the event bus is built at startup | Publish events on the cluster's Redis (`fcp:events` and `fcp:event_stream`) for the events server and `fcp-jobs` to read. Needs `[storage] redis_url`. |
| `events.webhooks` | records | secret |  | content: platform webhooks, the `webhook_endpoints` table (§2.9, C9) | Platform webhooks: URLs the node posts its events to, each with a filter and an optional signing secret. |

### `[header_manipulation]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `header_manipulation.enabled` | boolean | `false` | service | live | Apply the header manipulation rules. Off by default. |
| `header_manipulation.rules` | records | `[]` |  | content: a `header_rules` table named by trunks (§2.9, C9) | The rules: which messages each matches, and what it adds, replaces, rewrites or removes. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.api_token` | string or none | secret | service | live | Bearer token for the HTTP API's protected routes, also taken as `?token=` by the wallboard WebSocket. Required with a non-loopback `bind_address`. |
| `http.bind_address` | string (address) | `127.0.0.1:8084` | node | restart: the socket is bound at startup | Where the node's HTTP API listens: health, status, calls, drain. Loopback by default; a non-loopback bind needs `api_token`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[media]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `media.codecs` | list of string | `["PCMU","PCMA"]` |  | never read: the codecs offered are the media engine's, answered from each leg's SDP | Codecs the node was to offer; never read. |
| `media.enable_recording` | boolean | `false` | service | live | Record every call this node anchors, through the tenant's consent step: the `platform` source (`docs/COMPLIANCE_FOLLOWUPS.md` §8.1). |
| `media.hold_music` | boolean | `true` | service | live | Holds answered by the node, with music played into the held leg — the holder's choice, the tenant's hold-music prompt, or the built-in default written to `prompts_dir` at startup. On, every call is anchored; off, holds are passed to the far phone (`docs/ENTERPRISE_CALLING.md` §3.3). |
| `media.prompts_dir` | string (path) | `/tmp/fcp/audio/prompts` | node | live | Where prompts' audio is played from: each tenant's under a directory of its own, written by the admin into its `prompts_dir`, so the two are one directory. The built-in hold music is written here at startup. |
| `media.public_ip` | string or none |  | node | live | The address phones send media to, put in this node's SDP. Needed behind NAT or in Docker; unset, `[sip] local_ip` or the detected address. |
| `media.recording_dir` | string (path) | `./recordings` | node | live | Where call recordings are written: under it, each tenant's calls by day. |
| `media.rtp_port_end` | integer | `20000` | node | restart: the RTP port range is allocated at startup | The last port of this node's RTP range. |
| `media.rtp_port_start` | integer | `10000` | node | restart: the RTP port range is allocated at startup | The first port of this node's RTP range. |
| `media.tts_cache_dir` | string (path) | `/tmp/fcp/tts_cache` | node | live | Where the speech the node has made is kept, to be played again without being made again. |
| `media.tts_engine` | string or none |  | service | live | A local text-to-speech engine, e.g. `kokoro`, run by `tts_python`, used when `tts_remote_url` is unset. With neither, the node has no speech. |
| `media.tts_python` | string or none (path) |  | node | live | The Python interpreter that runs the local engine, e.g. `.venv/bin/python3`. |
| `media.tts_remote_token` | string or none | secret | platform | live | Bearer token for `tts_remote_url`. |
| `media.tts_remote_url` | string or none (url) |  | platform | live | The shared `fcp-tts-server`. Set, speech is made there rather than by a local engine. |
| `media.tts_voice` | string or none |  | service | live | The voice speech is made in when a prompt names none, e.g. `af_heart` for Kokoro. |
| `media.voicemail_greetings_dir` | string or none (path) |  | node | live | Where the mailboxes' greetings are, shared with the admin and the voicemail server: what a caller hears is played from here, and greetings recorded from `*98` and personalized greetings are written here (#343). Unset, `/var/fcp/voicemail/greetings`. |
| `media.voicemail_recordings_dir` | string or none (path) |  | node | live | Where the voicemail server keeps its messages, when this node's `*98` plays and deletes them (`docs/DEEP_TESTING.md` D8): a message is read only from here or `recording_dir`. |

### `[pbx]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.cmc` | records | (see the description) |  | content: client matter codes, a table per tenant with a page (§2.9, C9) | Client matter codes: which calls ask for one, and which are valid. |
| `pbx.enabled` | boolean | `true` | service | restart: the PBX features are built at startup | The PBX features: feature codes, hunt groups, parking, pickup, intercom, client matter and authorization codes. On by default. |
| `pbx.fac` | records | (see the description) |  | content: forced authorization codes, a table per tenant with a page (§2.9, C9) | Forced authorization codes: which calls need one, and which are valid. |

### `[pbx.feature_codes]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.feature_codes.agent_login` | string | `*50` | platform | live | Log the caller in as a queue agent. Default `*50`. |
| `pbx.feature_codes.agent_logout` | string | `*51` | platform | live | Log the caller out as a queue agent. Default `*51`. |
| `pbx.feature_codes.assistant_off` | string | `*68` | platform | live | An assistant opts out. Default `*68`. |
| `pbx.feature_codes.assistant_on` | string | `*67` | platform | live | An assistant opts in to handling their executives' calls. Default `*67`. |
| `pbx.feature_codes.call_on_behalf` | string | `*64` | platform | live | An assistant places a call for their executive, followed by the number. Default `*64`. |
| `pbx.feature_codes.call_waiting_off` | string | `*57` | platform | live | Turn call waiting off. Default `*57`. |
| `pbx.feature_codes.call_waiting_on` | string | `*56` | platform | live | Turn call waiting on. Default `*56`. |
| `pbx.feature_codes.directed_pickup` | string | `""` | platform | live | Directed pickup, followed by an extension (`*9` + `1001`): answer the call ringing there. Empty — the default — turns it off. |
| `pbx.feature_codes.dnd_off` | string | `*79` | platform | live | Turn do not disturb off. Default `*79`. |
| `pbx.feature_codes.dnd_on` | string | `*78` | platform | live | Turn do not disturb on. Default `*78`. |
| `pbx.feature_codes.executive_off` | string | `*66` | platform | live | An executive turns their assistants' handling off. Default `*66`. |
| `pbx.feature_codes.executive_on` | string | `*65` | platform | live | An executive turns their assistants' handling on. Default `*65`. |
| `pbx.feature_codes.executive_push` | string | `*63` | platform | live | An assistant pushes the call they are on to their executive (`docs/ENTERPRISE_CALLING.md` §3.10). Default `*63`. |
| `pbx.feature_codes.find_me_off` | string | `*61` | platform | live | Turn find-me off. Default `*61`. |
| `pbx.feature_codes.find_me_on` | string | `*60` | platform | live | Turn find-me on. Default `*60`. |
| `pbx.feature_codes.forward_all_off` | string | `*73` | platform | live | Stop forwarding every call. Default `*73`. |
| `pbx.feature_codes.forward_all_on` | string | `*72` | platform | live | Forward every call, followed by the target (`*72` + number). Default `*72`. |
| `pbx.feature_codes.forward_busy_off` | string | `*91` | platform | live | Stop forwarding calls when busy. Default `*91`. |
| `pbx.feature_codes.forward_busy_on` | string | `*90` | platform | live | Forward calls when busy, followed by the target. Default `*90`. |
| `pbx.feature_codes.forward_no_answer_off` | string | `*93` | platform | live | Stop forwarding calls not answered. Default `*93`. |
| `pbx.feature_codes.forward_no_answer_on` | string | `*92` | platform | live | Forward calls not answered, followed by the target. Default `*92`. |
| `pbx.feature_codes.group_pickup` | string | `""` | platform | live | Group pickup, dialed alone: answer a call ringing in the caller's pickup group. Empty — the default — turns it off. |
| `pbx.feature_codes.hoteling_login` | string | `*88` | platform | live | Sign in to a host phone as a hoteling guest (`docs/ENTERPRISE_CALLING.md` §3.8). Default `*88`. |
| `pbx.feature_codes.hoteling_logout` | string | `*89` | platform | live | Sign out of a host phone. Default `*89`. |
| `pbx.feature_codes.intercom_oneway` | string | `""` | platform | live | One-way intercom (only the caller is heard), followed by an extension. Empty — the default — turns it off. |
| `pbx.feature_codes.intercom_twoway` | string | `""` | platform | live | Two-way intercom, followed by an extension. Empty — the default — turns it off. |
| `pbx.feature_codes.park` | string | `*70` | platform | live | Park the call on hold in the caller's parking lot, dialed alone or followed by a slot (`docs/PARKING.md`). Default `*70`. |
| `pbx.feature_codes.retrieve` | string | `*71` | platform | live | Retrieve a parked call, followed by its slot (`*71` + `701`). Default `*71`. |
| `pbx.feature_codes.voicemail_access` | string | `*98` | platform | live | Voicemail: alone, the caller's own mailbox; followed by an extension, that mailbox. Default `*98`. |

### `[pbx]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.hoteling_sweep_secs` | integer | `60` | service | live | How often a node ends the hoteling sessions that have run out (`docs/ENTERPRISE_CALLING.md` §3.8), in seconds. |
| `pbx.hunt_groups` | records | `{}` |  | content: hunt groups, a table per tenant with a page (§2.9, C9) | Hunt groups kept in the file, by extension (e.g. `"5000"`). |

### `[pbx.parking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.parking.enabled` | boolean | `false` | service | restart: the parking timeout sweep is started at startup | Run the sweep that times parked calls out, every lot's. Off — the default — a parked call waits until it is retrieved or hangs up. |
| `pbx.parking.orbit_end` | integer | `720` | service | live | The last slot of the node's lot. |
| `pbx.parking.orbit_start` | integer | `701` | service | live | The first slot of the node's lot. |
| `pbx.parking.timeout_seconds` | integer | `60` | service | live | Seconds a call parked in the node's lot waits before it times out. |

### `[pbx]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.pickup_groups` | records | `{}` |  | content: pickup groups, a table per tenant with a page (§2.9, C9) | Pickup groups kept in the file, by name. |

### `[presence]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `presence.auto_phone_state` | boolean | `true` | service | live | Show a person as on the phone while they are in a call. Default: on. |
| `presence.cleanup_interval_secs` | integer | `60` | service | live | Seconds between sweeps of expired watchers and publications. Default: 60. |
| `presence.composition_enabled` | boolean | `false` | service | live | Compose one presence from all of a person's devices' publications. Default: off. |
| `presence.default_subscription_expiry_secs` | integer | `3600` | service | live | Seconds a subscription lasts when the SUBSCRIBE names no expiry. Default: 3600. |
| `presence.enabled` | boolean | `false` | service | restart: the presence service is started at startup | Run the presence service on this node: SUBSCRIBE and PUBLISH are answered and watchers notified. Off by default. |
| `presence.federation` | table | (see the description) |  | never read: nothing subscribes to a remote domain: the federation manager is built and never given a subscription | Presence across domains; never read. |
| `presence.max_notify_retries` | integer | `3` | service | live | Times a NOTIFY that failed is sent again. Default: 3. |
| `presence.max_presentities` | integer | `10000` | service | live | Presentities the node tracks at once; past it a new one is refused. Default: 10000. |
| `presence.max_publish_expiry_secs` | integer | `3600` | service | live | The longest a PUBLISH lasts, in seconds; a device asking for more gets this. Default: 3600. |
| `presence.max_subscription_expiry_secs` | integer | `86400` | service | live | The longest subscription granted, in seconds; a SUBSCRIBE asking for more gets this. Default: 86400. |
| `presence.max_watchers_per_presentity` | integer | `100` | service | live | Watchers one presentity may have; zero is no limit. Default: 100. |
| `presence.min_publish_expiry_secs` | integer | `60` | service | live | The shortest a PUBLISH lasts, in seconds; a device asking for less gets this. Default: 60. |
| `presence.min_subscription_expiry_secs` | integer | `60` | service | live | The shortest subscription granted, in seconds; a SUBSCRIBE asking for less gets this. Default: 60. |
| `presence.notify_delay_ms` | integer | `50` | service | live | Milliseconds a NOTIFY waits after a change, so changes close together go as one. Default: 50. |
| `presence.notify_retry_base_delay_ms` | integer | `1000` | service | live | Milliseconds before a failed NOTIFY's first retry, doubled each time. Default: 1000. |
| `presence.notify_retry_max_delay_ms` | integer | `30000` | service | live | The longest wait between NOTIFY retries, in milliseconds. Default: 30000. |
| `presence.publish_expiry_warn_threshold_pct` | integer | `80` | service | live | Percent of a publication's lifetime after which an expiry warning event is raised. Default: 80. |
| `presence.publish_rate_limit_per_aor` | integer | `60` |  | never read: only the per-address limits are enforced | PUBLISHes a minute for one presentity; never read. |
| `presence.publish_rate_limit_per_ip` | integer | `30` | service | live | PUBLISHes a minute one source address may send. Default: 30. |
| `presence.subscribe_rate_limit_per_aor` | integer | `50` |  | never read: only the per-address limits are enforced | SUBSCRIBEs a minute for one presentity; never read. |
| `presence.subscribe_rate_limit_per_ip` | integer | `20` | service | live | SUBSCRIBEs a minute one source address may send. Default: 20. |
| `presence.winfo_enabled` | boolean | `false` | service | live | Answer subscriptions to the watcher-info event package (`presence.winfo`, RFC 3857). Default: off. |

### `[push]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `push.apns` | records | secret |  | content: push apps, a table of their own with keys sealed (§2.9, C9) | Apple's push service, one entry per team. |
| `push.fcm` | records | secret |  | content: push apps, a table of their own with keys sealed (§2.9, C9) | Google's, one entry per project. |
| `push.max_expires` | integer or none |  | platform | live | The longest a push binding is kept (seconds): its app re-registers when it runs, and is woken when a call needs it. Seven days unless set. |
| `push.payload` | one of full, minimal | `full` | platform | live | What a call's push says about the caller: `full` (name and number) or `minimal` (only the call). |
| `push.relay` | records | secret |  | content: push apps, a table of their own (§2.9, C9) | A site's: no keys here, each push sent up the site's link for the cloud to send. The apps above are listed without their keys. |

### `[queue]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `queue.auto_pause_resume_secs` | integer | `0` | service | live | Seconds a paused agent stays paused before being resumed. Zero — the default — resumes only by hand. |
| `queue.default_max_concurrent_calls` | integer | `1` | service | live | Calls an agent takes at once, unless their own setting says otherwise. Default: 1. |
| `queue.default_tenant_id` | string or none |  |  | never read: a queue's calls are in the call manager's `[service] default_tenant_id` | The tenant of the queues' own calls and events; never read. |
| `queue.enabled` | boolean | `false` | service | restart: the queue system is started at startup | Run the queue system on this node. Off by default. |
| `queue.max_no_answer` | integer | `3` | service | live | Calls in a row an agent may leave unanswered before being set away. Zero never sets them away. |
| `queue.max_ring_time_secs` | integer | `20` | service | live | Seconds an agent's phone rings before the next agent is tried. |
| `queue.max_wrap_up_extensions` | integer | `3` | service | live | Times an agent may extend their wrap-up after one call. |
| `queue.queue_audio_dir` | string or none (path) |  | node | live | Where the queues' audio prompts are (WAV, 8 kHz mono 16-bit). Unset, no position is announced, whatever a queue's `announce_position` says. |
| `queue.queues` | records | `{}` |  | content: queues, the `queue_configs` table (§2.9, C9) | Queues kept in the file, by name, beside those made on the admin API. |
| `queue.recording_dir` | string or none (path) |  | node | live | Where the calls of a queue that records them are written. Unset, no queue call is recorded. |
| `queue.service_level_threshold_secs` | integer | `20` | service | live | Seconds within which an answered call counts as within the service level, for the `service_level_pct` statistic. |
| `queue.stats_publish_interval_secs` | integer | `5` | service | live | Seconds between the queue statistics published on the event bus. Zero publishes none. Default: 5. |
| `queue.store_sync_secs` | integer | `30` | service | live | How often the queues made on the admin API are read again from the database: a queue made, changed or removed there takes effect within this many seconds, with no signal to the node. |
| `queue.webhook_url` | string or none (url) |  | service | live | A URL every queue event is posted to as JSON, through the same delivery as `[events] webhooks`. Unset, none is posted. |
| `queue.wrap_up_extension_secs` | integer | `30` | service | live | Seconds an agent's request adds to their wrap-up. |
| `queue.wrap_up_time_secs` | integer | `10` | service | live | Seconds after a call ends before its agent is offered another. |

### `[registrar]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `registrar.auth_enabled` | boolean | `true` | service | live | Challenge REGISTERs with SIP digest authentication. Required when a SIP listener is on a non-loopback address. |
| `registrar.auth_invites` | boolean | `true` | service | live | Require a digest on INVITE as well as on REGISTER (`docs/EDGE_SECURITY.md` §2.1). On by default since v0.25.397 (off for v0.25.224–396, with a warning at startup; `docs/DEEP_TESTING.md` D2 found the promised flip never made). Off, a call is authorised by the address it came from, so anything that can source packets from a registered device's address — the same NAT, the same office LAN, a compromised handset beside it — places calls as that user, at that tenant's cost; a warning says so at startup. Without `auth_enabled` there are no credentials to check, and nothing is challenged either way. When it is on, a carrier arriving on an enabled trunk and a peer in `[e911] trusted_edges` are still admitted by source; everything else, loopback included, is challenged. An embedded component that INVITEs this node over loopback therefore needs a place in `trusted_edges` or credentials of its own. |
| `registrar.cache_ttl_secs` | integer | `30` | service | live | Seconds a registration lookup is kept before the store is read again (`docs/MULTI_REGION_FOLLOWUPS.md` §2.1, phase 2). Zero reads the store on every lookup, as this node did before the cache. A REGISTER or deregistration this node handles is seen by its next lookup whatever the TTL. One another node handles is seen when its registration event arrives — which needs `[events] use_redis`, and in another region the events server's bridge — and within the TTL at the latest when no event does: a standalone `fcp-registrar` publishes none, so behind one this is how long a phone that has just registered can go unfound here. |
| `registrar.default_expires` | integer | `3600` |  | never read: the expiry is the device's, within siphon-rs's limits | Registration expiry in seconds when a REGISTER names none; never read. |
| `registrar.digest_uri_check` | boolean | `true` | service | live | Whether a digest must be signed for the Request-URI it arrives on (RFC 3261 §22.4). On, one signed for another URI is answered `400`; off, it is logged and accepted — for a client or a proxy on the way that signs another form of the address (SIPp signs `sip:<host>:<port>` unless given `-auth_uri`). |
| `registrar.domain_aliases` | list of string | `[]` | platform | live | Domains that name the same place, e.g. `["fcp.local", "192.168.1.225", "pbx.example.com"]`: a lookup of `alice@192.168.1.225` also finds `alice@fcp.local` and `alice@pbx.example.com`. Empty, each domain stands alone. |
| `registrar.enabled` | boolean | `true` | node | restart: the registrar is started or not at startup | Run the SIP registrar on this node. Off, it takes no REGISTERs and, with `[[trunks]]`, runs as a session manager. |
| `registrar.max_expires` | integer | `86400` |  | never read: the expiry is the device's, within siphon-rs's limits | The longest registration granted, in seconds; never read. |
| `registrar.min_expires` | integer | `60` |  | never read: the expiry is the device's, within siphon-rs's limits | The shortest registration granted, in seconds; never read. |
| `registrar.provisioning_url` | string or none (url) |  | platform | live | Where the admin is, e.g. `https://pbx.example.com`: told to every phone a REGISTER succeeds for in `X-FCP-Provisioning-Url`, so the softphone finds its settings and branding (`docs/SOFTPHONE.md` §2.5). Unset, the header is not sent. |
| `registrar.realm` | string | `fcp.local` | platform | live | The SIP realm digests are made in; the platform's, set once (`docs/SINGLE-NODE-SETUP.md`). |

### `[routing]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `routing.hot_reload` | boolean | `false` | service | live | Read `rules_file` again when it changes on disk. |
| `routing.rules_file` | string or none (path) |  | node | live | The node's own routing policies, a YAML file. Unset, no policy rules are applied from a file. |

### `[security]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `security.acl` | records | `{"default_action":"Allow","rules":[]}` |  | content: sign-in security's allow and deny rules, `sip_source_rules` (§2.9, C9) | Addresses this node answers at all. Empty rules with an `Allow` default — which is the default — refuse nobody. |
| `security.malformed_policy` | one of drop, log_and_drop | `log_and_drop` | service | live | What to do with a message that is not SIP: `log_and_drop` — the default — or `drop`, which leaves the log out of it. |
| `security.max_invite_cps_per_source` | integer | `20` | service | live | Calls per second one source address may start. Zero is no limit. The default bounds a flood without refusing anything a working deployment does: a busy office behind one NAT peaks at a few calls a second, and this is several times that. A carrier trunk that legitimately exceeds it is either listed in `[e911] trusted_edges`, which is exempt, or given a higher limit here. Every INVITE counts, before anything is checked of it: a call challenged under `[registrar] auth_invites` costs two, the challenged attempt and the retry with credentials. Not counting an INVITE that carries credentials would mean checking them first, a database read for every packet of a flood. Default: 20. |
| `security.max_message_bytes` | integer | `65536` | service | live | The largest SIP message this node will look at. A datagram larger than this is dropped before it is parsed. In bytes, 1 to 1,048,576; default 65,536. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | live | The tenant a request names none of is taken to be in: a phone whose registration or call carries no tenant, and the node's own queues, PBX features and HTTP routes. The nil tenant when unset. |
| `service.drain_wait_secs` | integer | `0` | service | live | How long a drain waits for the calls this node is carrying before it ends what is left (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). Zero — the default — is the behaviour every node had before there was a drain: SIGTERM stops the node where it stands. |
| `service.node_id` | string | `cm-<random UUID>` |  | bootstrap | This node's id: in cluster membership, on the calls it carries and on the Services page. `cm-<uuid>`, fresh per run, when unset. |
| `service.service_type` | string | `call-manager` |  | bootstrap | The kind of service this node is in cluster membership, `call-manager`: the admin finds call managers by it, so leave it unset. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.auth_block_secs` | integer | `900` | service | live | How long a source that failed authentication too often is blocked, in seconds (1 to 86,400). |
| `sip.local_ip` | string or none |  | node | live | The address this node puts in its SIP address, Contact and Via, and advertises to the cluster. Unset with `udp_bind` on every interface, it is detected from the host, and `[media] public_ip` takes it too when that is unset. |
| `sip.local_uri` | string or none (uri) |  | node | live | This node's own SIP address, in the requests it sends. Unset, it is made from `local_ip` (or the bind address) and `udp_bind`'s port. |
| `sip.max_auth_failures_per_source` | integer | `20` | service | live | Failed digest authentications from one source address within a minute before it is blocked for `auth_block_secs`: nothing from it is read until the block ends. Only wrong credentials answering a challenge this node issued count, and never from a source exempt from `max_messages_per_source`. `0` blocks nobody (`docs/EDGE_SECURITY.md` §2.8). |
| `sip.max_messages_per_source` | integer | `200` | service | live | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.sips_bind` | string (address) | `0.0.0.0:5061` | node | restart: the socket is bound at startup | SIP over TLS: where it listens once `tls_cert_path` and `tls_key_path` are set; without them there is no TLS listener. |
| `sip.tcp_bind` | string (address) | `0.0.0.0:5060` | node | restart: the socket is bound at startup | SIP over TCP: where it listens. |
| `sip.tls_ca_path` | string or none (path) |  | node | live | A CA certificate (PEM) trusted for the TLS connections this node opens — a trunk to a cloud SBC whose certificate is not from a public CA (`docs/HYBRID_CONTROL_PLANE.md` §3.6) — beside the system's roots. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart: the listener's TLS identity is loaded at startup | The SIP listener's TLS certificate (PEM), for `sips_bind` and `wss_bind`. |
| `sip.tls_key_path` | string or none (path) |  | node | restart: the listener's TLS identity is loaded at startup | The SIP listener's TLS private key (PEM), for `sips_bind` and `wss_bind`. |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart: the socket is bound at startup | SIP over UDP: where it listens. Its port is also the one the node puts in its own SIP address. |
| `sip.ws_bind` | string or none (address) |  | node | restart: the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart: the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. Needs `tls_cert_path` and `tls_key_path`. |

### `[stir_shaken]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `stir_shaken.cert_cache_max_entries` | integer | `1000` | service | live | The most callers' certificates kept (1 to 100,000). Default: 1000. |
| `stir_shaken.cert_cache_ttl_secs` | integer | `3600` | service | live | Seconds a fetched caller's certificate is kept before it is fetched again (1 to 86,400). Default: 3600. |
| `stir_shaken.cert_fetch_timeout_secs` | integer | `5` | service | live | Seconds to wait for a caller's certificate before verification fails (1 to 30). Default: 5. |
| `stir_shaken.enabled` | boolean | `false` | service | live | Verify the Identity header of calls from trunks that ask for it, and sign outbound calls when a signing key is set. Off by default. |
| `stir_shaken.signing_cert_path` | string or none |  |  | never read: the certificate is published at `signing_cert_url`; the file is never read | PEM X.509 certificate for signing. |
| `stir_shaken.signing_cert_url` | string or none (url) |  | service | live | HTTPS URL where the signing certificate is published, put in each PASSporT as `x5u`; set with `signing_key_path`. |
| `stir_shaken.signing_key_path` | string or none (path) |  | node | live | PEM ECDSA P-256 private key outbound calls are signed with; set with `signing_cert_url`. Unset, nothing is signed. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.acquire_timeout_secs` | integer | `5` | node | restart: the pool is made at startup | Seconds a request waits for a database connection before it fails. A REGISTER or an INVITE that waits longer has been given up on by the phone. Default: 5. |
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart: the pool is sized when it is made | Connections to PostgreSQL the node may hold. |
| `storage.max_replica_lag_secs` | integer | `5` | service | live | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis, e.g. `redis://redis:6379`: cluster membership and leases, the event bus under `[events] use_redis`, the service beacon, and registrations under `registration_backend = "redis"`. |
| `storage.registration_backend` | string or none |  | service | restart: the registration store is chosen at startup | Where registrations are kept: `redis` keeps them in `redis_url`'s Redis and everything else in PostgreSQL. Unset, or `redis` without a `redis_url`, they are in PostgreSQL. |

### `[stt]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `stt.language` | string | `en-US` | service | live | The language a recognition is in when it names none, e.g. `en-US`. |
| `stt.provider` | records | secret |  | content: a speech account, `speech_accounts` as a platform row (§2.9, C9) | The engine and its account: `type` is `deepgram`, `openai`, `local` (faster-whisper in a Python worker) or `remote` (the shared `fcp-tts-server`), with its key, model or URL. |

### `[trunk_routing]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `trunk_routing.refresh_secs` | integer | `60` | service | live | Seconds between re-reads of the tenants' trunks when nothing has told the node they changed. `system.config_changed` from the API is the fast path; this is the backstop, for a node that missed it. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `trunks` | records | `[]` |  | content: platform trunks, the `trunks` table (§2.9, C9) | Platform trunks kept in the file. With trunks here and `[registrar] enabled = false`, the node runs as a session manager. |
