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
