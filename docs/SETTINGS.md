# Settings

Every setting of every service, generated from the catalog in `crates/fcp-settings` (`docs/CONFIGURATION_IN_DATABASE.md` §2.1). Do not edit: run `FCP_WRITE_SETTINGS=1 cargo test -p fcp-settings --test catalog` after changing a configuration struct, and CI compares the result.

Each setting is:

- **scope**: `platform` (one value for the deployment), `service` (every node of the kind) or `node` (one machine; may be set for the kind as a default);
- **applied**: `live` (taken without a restart; `live, for new calls` and the like when what is running keeps the value it started with), `restart (why)` (one of a closed list: `socket`, `pool`, `directory`, `device`, `lifeline`, `counting`, `store`, or `not yet live` for what phases L1–L5 of `docs/LIVE_SETTINGS.md` make live; then the reason a running process cannot take it), `bootstrap` (needed before the database is reached, so given by the node's file or environment and never stored), `never read` (accepted with a warning for one release, then refused) or `content` (records that move to a table of their own, §2.9);
- **secret**: stored sealed and never shown.

A key is written as the file writes it. `[]` stands for any entry of an array of tables and `*` for any name of a table of tables.

| service | binary | settings | read from |
|---|---|---|---|
| [registrar](#registrar) | `fcp-registrar` | 46 | the store |
| [api-gateway](#api-gateway) | `fcp-api-gateway` | 36 | the store |
| [jobs](#jobs) | `fcp-jobs` | 54 | the store |
| [backup](#backup) | `fcp-backup` | 30 | the store |
| [link](#link) | `fcp-link` | 34 | the store |
| [sbc](#sbc) | `fcp-sbc` | 155 | the store |
| [call-manager](#call-manager) | `fcp-call-manager` | 238 | the store |
| [conference](#conference) | `fcp-conference-server` | 192 | the store |
| [ivr](#ivr) | `fcp-ivr` | 94 | the store |
| [voicemail](#voicemail) | `fcp-voicemail-server` | 97 | the store |
| [media](#media) | `fcp-media-server` | 40 | the store |
| [webrtc-gateway](#webrtc-gateway) | `fcp-webrtc-gateway` | 69 | the store |
| [tts](#tts) | `fcp-tts-server` | 26 | the store |
| [presence](#presence) | `fcp-presence-server` | 56 | the store |
| [admin](#admin) | `fcp-admin` | 119 | the store |
| [events](#events) | `fcp-events-server` | 71 | the store |

## Shared keys

One platform setting each, stored under its first name and read by each service under its own (`docs/CONFIGURATION_IN_DATABASE.md` §2.10). Set the first name; the others are refused at the platform.

| stored as | also read as |
|---|---|
| `api.session.signing_key` | events `auth.session_signing_key` |
| `api.session.previous_signing_keys` | events `auth.previous_session_signing_keys` |
| `api.sso.public_url` | admin `api.provisioning.public_url`, events `voicemail_email.public_url`, link `voicemail_email.public_url` |

## registrar


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live, for new calls | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live, for new calls | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live, for new calls | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live, for new calls | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live, for new calls | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live, for new calls | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live, for new calls | Seconds to put in `Retry-After` when refusing. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.api_token` | string or none | secret | service | live | Bearer token for the operator routes — `/status` and `/drain`. `/health` and `/ready` never need it, so probes stay simple. A public bind requires this to be set (`docs/DEPLOYMENT_GAPS.md` §1.3). |
| `http.bind_address` | string (address) | `127.0.0.1:8083` | node | restart (not yet live): the socket is bound at startup | Bind address for the health, status and drain endpoints. Loopback by default, like every other binary's; a non-loopback bind needs `api_token`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[push]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `push.apns` | records | secret |  | content: the platform's `push_apps`, keys sealed, at System › Push Apps (C9e) | Apple's push service, one entry per team. |
| `push.fcm` | records | secret |  | content: the platform's `push_apps`, keys sealed, at System › Push Apps (C9e) | Google's, one entry per project. |
| `push.max_expires` | integer or none |  | platform | live | The longest a push binding is kept (seconds): its app re-registers when it runs, and is woken when a call needs it. Seven days unless set. |
| `push.payload` | one of full, minimal | `full` | platform | live | What a call's push says about the caller: `full` (name and number) or `minimal` (only the call). |
| `push.relay` | records | secret |  | content: the platform's `push_apps`, its token sealed, at System › Push Apps (C9e) | A site's: no keys here, each push sent up the site's link for the cloud to send. The apps above are listed without their keys. |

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

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.auth_block_secs` | integer | `900` | service | live | How long a source that failed authentication too often is blocked, in seconds (1 to 86,400). |
| `sip.max_auth_failures_per_source` | integer | `20` | service | live | Failed digest authentications from one source address within a minute before it is blocked for `auth_block_secs`: nothing from it is read until the block ends. Only wrong credentials answering a challenge this node issued count, and never from a source exempt from `max_messages_per_source`. `0` blocks nobody (`docs/EDGE_SECURITY.md` §2.8). |
| `sip.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport's limiter is set once, before the first packet | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.sips_bind` | string (address) | `0.0.0.0:5061` | node | restart (socket): the socket is bound at startup | SIP over TLS: where it listens. |
| `sip.tcp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over TCP: where it listens. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The SIP listener's TLS certificate (PEM). |
| `sip.tls_key_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The SIP listener's TLS private key (PEM). |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over UDP: where it listens. |
| `sip.ws_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica is set up with it when the pool is made | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis this registrar's service beacon is written to, so the admin's Services page lists it (`docs/SERVICES.md`). Unset, it is not listed. |

## api-gateway


### `[backends.admin]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backends.admin.connection_timeout` | integer | `5` | service | live | How long connecting to the backend may take, in seconds. |
| `backends.admin.health_check_interval` | integer | `10` | service | live | How often the gateway probes this backend in the background; the last probe is what `GET /gateway/status` reports (seconds). |
| `backends.admin.health_check_path` | string or none |  | platform | live | Health check path. Unset, the kind's own: `/api/v1/health` for the admin backend, `/health` for the events server and jobs. |
| `backends.admin.url` | string (url) | `http://localhost:8080` | platform | live | The backend's base URL, which requests under its prefix are sent to. |

### `[backends.events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backends.events.connection_timeout` | integer | `5` | service | live | How long connecting to the backend may take, in seconds. |
| `backends.events.health_check_interval` | integer | `10` | service | live | How often the gateway probes this backend in the background; the last probe is what `GET /gateway/status` reports (seconds). |
| `backends.events.health_check_path` | string or none |  | platform | live | Health check path. Unset, the kind's own: `/api/v1/health` for the admin backend, `/health` for the events server and jobs. |
| `backends.events.url` | string (url) | `http://localhost:8080` | platform | live | The backend's base URL, which requests under its prefix are sent to. |

### `[backends.jobs]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backends.jobs.connection_timeout` | integer | `5` | service | live | How long connecting to the backend may take, in seconds. |
| `backends.jobs.health_check_interval` | integer | `10` | service | live | How often the gateway probes this backend in the background; the last probe is what `GET /gateway/status` reports (seconds). |
| `backends.jobs.health_check_path` | string or none |  | platform | live | Health check path. Unset, the kind's own: `/api/v1/health` for the admin backend, `/health` for the events server and jobs. |
| `backends.jobs.url` | string (url) | `http://localhost:8080` | platform | live | The backend's base URL, which requests under its prefix are sent to. |

### `[cache]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cache.default_ttl` | integer | `60` | service | live | How long a cached response is served, in seconds. |
| `cache.enabled` | boolean | `false` | service | live | Enable caching (disabled by default for security — enable explicitly) |
| `cache.get_only` | boolean | `true` | service | live | Cache only GET requests' responses. |

### `[cors]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cors.allow_all_origins` | boolean | `true` | platform | restart (not yet live): the CORS layer is built into the router at startup | Answer every origin's preflight; `allowed_origins` is then ignored. |
| `cors.allow_credentials` | boolean | `false` |  | never read: the CORS layer never allows credentials | Allow credentials |
| `cors.allowed_origins` | list of string | `[]` | platform | restart (not yet live): the CORS layer is built into the router at startup | The origins browsers may call from, when `allow_all_origins` is off. |
| `cors.enabled` | boolean | `true` | platform | restart (not yet live): the CORS layer is built into the router at startup | Answer browsers' cross-origin requests (CORS). |

### `[gateway]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `gateway.bind_address` | string (address) | `0.0.0.0:8000` | node | restart (not yet live): the socket is bound at startup | Where the gateway listens: its public address. |
| `gateway.compression_enabled` | boolean | `true` | service | restart (not yet live): the compression layer is built into the router at startup | Compress responses a client accepts compressed. |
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

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

## jobs


### `[cdr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr.batch` | integer | `500` | service | live | Records per batch, and how long a read waits for the first. |
| `cdr.batch_wait_ms` | integer | `200` | service | live | How long a read waits for the first record of a batch, in milliseconds. |
| `cdr.cache_secs` | integer | `60` | service | live | How long a tenant's rate plan and numbers are cached. |
| `cdr.claim_idle_secs` | integer | `60` | service | live | An entry a consumer has held this long without acknowledging is taken over: that consumer is gone. |
| `cdr.database_url` | string (url) | secret |  | bootstrap | The system of record the records are stored in. |
| `cdr.enabled` | boolean | `false` | service | restart (not yet live): the processor is started at startup | Run the processor in this `fcp-jobs`. |
| `cdr.key_prefix` | string | `fcp:` | platform | restart (store): the stream is opened at startup | The nodes' Redis key prefix; the stream is `<prefix>cdrs`. |
| `cdr.max_connections` | integer | `10` | node | restart (pool): the pool is sized when it is made | Database connections the processor may hold. |
| `cdr.region` | string or none |  | node | live | Region stamped on the events this processor publishes; falls back to `FCP_REGION`. |
| `cdr.retain_hours` | integer | `24` | service | live | Acknowledged entries are kept this long for replay before the stream is trimmed. |

### `[cdr_archive]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr_archive.database_url` | string (url) | secret |  | bootstrap | The system of record the archive is written from; it must be the primary, not a replica. |
| `cdr_archive.directory` | string or none (path) |  | node | live | The archive directory when `target = "directory"`. |
| `cdr_archive.enabled` | boolean | `false` | service | restart (not yet live): the archive is started at startup | Run the CDR archive in this `fcp-jobs`. |
| `cdr_archive.every_secs` | integer | `3600` | service | live | How often a run starts. |
| `cdr_archive.grace_secs` | integer | `7200` | service | live | How long after a UTC day ends it is written. Records reaching the store later cost a second write of the day. |
| `cdr_archive.key_prefix` | string | `fcp:` | platform | restart (store): the publisher is made at startup | The Redis key prefix `cdr.archived` is published under. |
| `cdr_archive.max_connections` | integer | `4` | node | restart (pool): the pool is sized when it is made | Database connections the archive may hold. |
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
| `health.bind_address` | string (address) | `0.0.0.0:8082` | node | restart (not yet live): the socket is bound at startup | Bind address for `/health` and `/ready`. |
| `health.enabled` | boolean | `true` | node | restart (not yet live): the listener is started at startup | Serve `/health` and `/ready`. |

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
| `redis.queue_prefix` | string | `fcp:jobs` | platform | restart (not yet live): the queue's keys are named at startup | Prefix of the job queue's Redis keys; every jobs node of a deployment uses the same. |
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

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[workers]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `workers.count` | integer | `the number of CPUs` | node | restart (not yet live): the workers are started at startup | Jobs run at once. |
| `workers.job_timeout` | integer | `300` | service | live | How long one job may run, in seconds. |
| `workers.poll_interval` | integer | `5` | service | live | How long a worker waits before looking again at an empty queue, in seconds. |
| `workers.shutdown_timeout` | integer | `30` | service | live | How long running jobs are given to finish at shutdown, in seconds. |

## backup


### `[backup]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backup.docker_socket` | string (path) | `/var/run/docker.sock` | node | restart (not yet live): what restores can do is decided at startup from what is mounted | The Docker socket, present when restores are switched on by `docker-compose.restore.yml` (for a full restore, B3c). |
| `backup.key_ring` | string or none (path) |  | node | live | The master key ring, put in a snapshot only for a destination that asks (`include_key`). |
| `backup.paths` | table | `{}` | node | live | The files backed up, by name: each a directory this service has mounted (read-only), stored under `/files/<name>` in a snapshot. |
| `backup.pg_dump` | string (path) | `pg_dump` | node | live | `pg_dump`, of the server's major version or newer. |
| `backup.poll_secs` | integer | `30` | service | live | How often requested and scheduled runs are looked for, in seconds. |
| `backup.rclone` | string (path) | `rclone` | node | live | `rclone`, which restic runs for an rclone destination. |
| `backup.restic` | string (path) | `restic` | node | live | The restic binary. |
| `backup.service_paths` | table | `{}` | node | live | Where a path a service writes into a row is here: the service's directory, as it names it, to where it is mounted on this service (`/app/data/recordings` = `/data/call-manager/recordings`). A tenant's lost files are found and put back through it (B3b). |
| `backup.ssh` | string (path) | `ssh` | node | live | The `ssh` client restic's SFTP backend runs. |
| `backup.ssh_keyscan` | string (path) | `ssh-keyscan` | node | live | `ssh-keyscan`, which a destination's test pins its host key with. |
| `backup.work_dir` | string (path) | `/var/lib/fcp-backup` | node | restart (directory): keys and restic's cache are laid out at startup | Where keys, known hosts and restic's cache are kept. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis, for this service's beacon and log lines; unset, neither. |

### `[events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `events.auth_token` | string or none | secret | platform | live | The bearer token the events server takes from services. `FCP_BACKUP_EVENTS_AUTH_TOKEN` wins. |
| `events.server_url` | string or none (url) |  | platform | live | The events server, for `system.backup_completed` and `system.backup_failed`; unset, none are sent. `FCP_BACKUP_EVENTS_SERVER_URL` wins: a node on another network than the services pins its own (the compose stack's bridge). |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.bind_address` | string (address) | `127.0.0.1:8096` | node | restart (not yet live): the socket is bound at startup | `/health` and `/ready`, and the admin's API (`/v1/...`). |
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

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's database: what is backed up, and where the destinations and runs are kept. `FCP_BACKUP_DATABASE_URL` wins. |

## link


### `[health]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `health.bind_address` | string (address) | `127.0.0.1:8096` | node | restart (not yet live): the socket is bound at startup | Bind address for `/health` and `/ready`. |

### `[link]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `link.cloud_ca` | string or none (path) |  |  | bootstrap | A CA to trust for the cloud's listeners, beside the system's. |
| `link.cloud_url` | string (url) | `""` |  | bootstrap | The cloud's enrollment listener, reached over TLS to enroll. |
| `link.enrollment_token` | string or none | secret |  | bootstrap | The one-time token, in the file or as `${NAME}` from the environment; needed only until the state directory holds a certificate. |
| `link.enrollment_token_file` | string or none (path) |  |  | bootstrap | A file holding the one-time token, in place of `enrollment_token`. |
| `link.heartbeat_interval_secs` | integer | `30` | service | restart (not yet live): the heartbeat's first interval is set at startup; the cloud's then rules | Seconds between heartbeats until the cloud says otherwise. |
| `link.link_url` | string (url) | `""` |  | bootstrap | The cloud's link listener, reached under mutual TLS once enrolled: heartbeats, the change feed and records shipped up. |
| `link.request_timeout_secs` | integer | `10` | service | restart (not yet live): the clients to the cloud are made at startup with it | Seconds a request to the cloud may take. |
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

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[site]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `site.database_url` | string or none (url) | secret |  | bootstrap | The site's Postgres; without it the link carries no configuration. |
| `site.feed_wait_secs` | integer | `25` | service | restart (not yet live): the sync is started at startup with it | Seconds the change feed is held open by the cloud before answering empty; the link asks again at once. |
| `site.file_roots` | list of string | `[]` | node | restart (not yet live): the cloud's requests are taken by a task started with them | The directories holding the site's recordings and voicemail — what the link may send up, or remove, at the cloud's request. A path outside them is refused. Empty: no file leaves or goes. |
| `site.firmware_dir` | string or none (path) |  | node | restart (directory): the firmware cache is started at startup, and the beacon measures it | Where the firmware images the tenant's targets name are kept, fetched from the cloud: the site admin's `[api.firmware] directory` (`docs/PROVISIONING.md` §11). Unset, the site's phones get no firmware. |
| `site.forward_events` | boolean | `true` | service | restart (not yet live): the event forwarder is started, or not, at startup | Forward the site's events (from its Redis stream) to the cloud, so the tenant's webhooks fire there. |
| `site.forward_logs` | boolean | `true` | service | restart (not yet live): the log forwarder is started, or not, at startup | Carry the site's services' warnings and errors to the cloud, so the platform sees a site's trouble on its Logs page (`docs/LOG_VIEWER.md` §5). Needs `redis_url`. |
| `site.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): the site's cluster reader is made at startup with it | Seconds a site service's beacon is believed without a new one. |
| `site.max_connections` | integer | `4` | node | restart (pool): the pool is sized when it is made | Connections to the site's Postgres the link may hold. |
| `site.push_token` | string or none | secret | service | live | What the site's call managers carry to the link's `/push` (their `[push.relay] token`), whose pushes the link sends up for the cloud to send (`docs/PUSH.md` §2.4). Unset, the link relays none. |
| `site.redis_url` | string or none (url) | secret |  | bootstrap | The site's Redis: its services' beacons and event stream. |
| `site.ship_batch` | integer | `200` | service | restart (not yet live): the shipper is started at startup with it | Records per batch sent up. |
| `site.ship_interval_secs` | integer | `5` | service | restart (not yet live): the shipper is started at startup with it | How often the site's records are looked at for shipping, when nothing was found to ship (`docs/HYBRID_CONTROL_PLANE.md` §3.3). |

### `[voicemail_email]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `voicemail_email.enabled` | boolean | `true` | service | restart (not yet live): the mailer is started at startup | Send the site's voicemail email from this link. |
| `voicemail_email.files_at` | string or none (path) |  | node | restart (not yet live): the mailer is made at startup with it | ...and where this link reads it. Both unset, a message's path is read as it is. |
| `voicemail_email.files_from` | string or none (path) |  | node | restart (not yet live): the mailer is made at startup with it | The directory the call managers write messages under, as they name it (their `/app/data`)... |
| `voicemail_email.interval_secs` | integer | `2` | service | restart (not yet live): the mailer is made at startup with it | How often due emails are sent. |
| `voicemail_email.public_url` | string or none (url) |  | platform | restart (not yet live): the mailer is made at startup with it | Where people reach the site's admin, for the email's link and logo: in the site's settings store its admin's `api.sso.public_url`, the platform's one public URL (`docs/CONFIGURATION_IN_DATABASE.md` §2.10). |
| `voicemail_email.transcription_wait_secs` | integer | `60` | service | restart (not yet live): the mailer is made at startup with it | How long an email waits for the message's transcription. |

## sbc


### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `redis_url`, so placement, drain and the call managers see this node. Off by default; the service beacon is written whenever `redis_url` is set. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[core.admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.admission.drain_register_expiry_secs` | integer | `60` | service | live, for new calls | The longest registration a draining node grants, in seconds (`docs/CAPACITY_AND_SURVIVABILITY.md` §6): a device comes back soon and is placed on a node that is serving. Zero keeps the expiry the device asked for. Default: 60. |
| `core.admission.include_retry_after` | boolean | `true` |  | never read: a refusal always carries `Retry-After: retry_after_secs` | Whether a 503 carries `Retry-After`. |
| `core.admission.max_concurrent_calls` | integer | `1000` | node | live, for new calls | Calls this node may carry at once. `0` is no limit. Default: 1000. |
| `core.admission.max_concurrent_registrations` | integer | `5000` | node | live, for new calls | Registrations this node may hold. `0` is no limit. Default: 5000. |
| `core.admission.max_cps` | integer | `100` | node | live, for new calls | Calls this node may start in one second; over it, a call is refused 503. `0` is no limit. Default: 100. |
| `core.admission.max_register_cps_per_aor` | integer | `0` | service | live, for new calls | REGISTERs a second for one AOR, across addresses (`0`, the default: no limit). |
| `core.admission.max_register_cps_per_source` | integer | `0` | service | live, for new calls | REGISTERs a second from one source address (`0`, the default: no limit). Every REGISTER counts, and a challenged registration is two of them, so `n` admits `n / 2` registrations a second from one address. |
| `core.admission.overload_action` | one of Reject, Queue | `Reject` | service | live, for new calls | What a call over the limits gets: `Reject` (the default) refuses it 503; `Queue` holds it up to `queue_timeout_secs` for room, at most `queue_max_size` calls at once. |

### `[core.admission.per_trunk_cps[]]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.admission.per_trunk_cps[].max_cps` | integer |  | node | live, for new calls | Calls a second this node may start on that trunk; over it, a call is refused 503. |
| `core.admission.per_trunk_cps[].trunk_name` | string |  | node | live, for new calls | The trunk this limit applies to, by name. |

### `[core.admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.admission.queue_max_size` | integer | `100` | service | live, for new calls | Calls held at once when `overload_action` is `Queue` (1 to 10,000); one more is refused 503. Default: 100. |
| `core.admission.queue_timeout_secs` | integer | `10` | service | live, for new calls | Seconds a held call waits for room when `overload_action` is `Queue` before it is refused 503 (1 to 60). Default: 10. |
| `core.admission.retry_after_secs` | integer | `5` | service | live, for new calls | Seconds put in `Retry-After` when a call or registration is refused for load (1 to 3600). Default: 5. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.cloud_edge_uri` | string or none (uri) |  | platform | live | The cloud's edge (its SBC) as a SIP URI, at a call manager of the cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a hybrid site serves is sent there. Unset, such a call is rung here, where nothing answers it. |
| `core.b2bua.conference_migration` | boolean | `true` | service | live, for new calls | When a conference node drains, carry out the REFER it sends on a conference call: a new leg to the node it names, the caller re-INVITEd, the old leg dropped. Off, the REFER is refused 603 and the caller is hung up when the node finishes draining. On by default. |
| `core.b2bua.conference_node_capacity` | integer | `0` | service | live, for new calls | Participants one conference node hosts for a room before new joiners are placed on another node (cascaded mixing); read by the call manager with cluster membership. `0`, the default, keeps every room on one node. |
| `core.b2bua.conference_server_uri` | string or none (uri) |  | platform | live | SIP URI of the conference server a call to a meeting's room number is sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is reached only through cluster placement. |
| `core.b2bua.conference_webinar_stage_share` | integer | `50` | service | live, for new calls | Percent of `conference_node_capacity` a webinar's stage node takes of its attendees before the rest go to edge nodes (`docs/WEBINARS.md` §2.7). Default: 50. |

### `[core.b2bua.forking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.forking.deduplicate_provisionals` | boolean | `true` | service | live, for new calls | Relay one of each provisional response (such as 180 Ringing) from forked legs, not one per leg. On by default. |
| `core.b2bua.forking.early_media_policy` | one of FirstOnly, None | `FirstOnly` | service | live, for new calls | Early media from forked legs: `FirstOnly` (the default) relays the first leg's; `None` relays none. |
| `core.b2bua.forking.max_parallel_legs` | integer | `10` | service | live, for new calls | The most legs one call rings at once. Default: 10. |
| `core.b2bua.forking.mode` | one of Single, Parallel, Sequential | `Single` |  | never read: ring groups and hunt groups choose their own forking | Forking mode: `Single`, `Parallel` or `Sequential`. |
| `core.b2bua.forking.propagate_cancel` | boolean | `true` |  | never read: the other legs are always cancelled | CANCEL the other legs when one answers. |
| `core.b2bua.forking.timeout` | integer | `30` | service | live, for new calls | Seconds to wait for any leg to answer before giving up, unless the call sets its own. Default: 30. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.insert_record_route` | boolean | `true` |  | never read: Record-Route is added to a response whenever it lacks one | Whether to insert Record-Route headers. |
| `core.b2bua.max_extension_digits` | integer | `6` | service | live, for new calls | The longest dialed string, in digits, taken as an extension; a longer all-digit string is normalized to E.164 as a phone number. Default: 6. |
| `core.b2bua.max_forwards` | integer | `70` |  | never read: requests always carry Max-Forwards: 70 | Max-Forwards for outbound requests (RFC 3261 §8.1.1.6). |

### `[core.b2bua.media_anchoring]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.media_anchoring.anchor_for_dtmf` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when DTMF must be heard, in `Conditional` mode. |
| `core.b2bua.media_anchoring.anchor_for_nat` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when NAT is detected, in `Conditional` mode. |
| `core.b2bua.media_anchoring.anchor_for_recording` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the call is recorded, in `Conditional` mode. |
| `core.b2bua.media_anchoring.anchor_for_transcoding` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the legs share no codec, in `Conditional` mode. |
| `core.b2bua.media_anchoring.mode` | one of Never, Always, Conditional | `Conditional` | service | live, for new calls | `Always` relays every call's media through this node (the SBC's default); `Never` never does, so its calls cannot be recorded here; `Conditional` (the plain default) decides per call. |
| `core.b2bua.media_anchoring.rewrite_sdp_connection` | boolean | `true` |  | never read: an anchored call's SDP is always rewritten | Rewrite SDP's c= line to the relay. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.relay_provisional_responses` | boolean | `true` |  | never read: provisional responses are always relayed | Whether to relay provisional (1xx) responses to the caller. |

### `[core.b2bua.session_timer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.session_timer.enabled` | boolean | `false` | service | live, for new calls | Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`) even when neither side asked for them, so a call whose far end vanished is ended. Off in the plain defaults; on in the SBC's. |
| `core.b2bua.session_timer.min_se_secs` | integer | `90` | service | live, for new calls | The shortest session interval accepted, in seconds (90 to 7200): a request asking for less is answered 422 with this as `Min-SE`. Default: 90. |
| `core.b2bua.session_timer.session_expires_secs` | integer | `1800` | service | live, for new calls | The session interval in seconds the node answers with when the caller asks for none or a longer one (90 to 86,400). Default: 1800. |

### `[core.b2bua.topology_hiding]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.topology_hiding.custom_user_agent` | string or none |  | service | live, for new calls | A Server header put in their place when `hide_user_agent` is on. Unset, none. |
| `core.b2bua.topology_hiding.hide_contact` | boolean | `false` | service | live, for new calls | Replace a relayed Contact with one naming `local_domain`. |
| `core.b2bua.topology_hiding.hide_record_route` | boolean | `false` | service | live, for new calls | Replace relayed Record-Route headers with one naming `local_domain`. |
| `core.b2bua.topology_hiding.hide_user_agent` | boolean | `false` | service | live, for new calls | Remove User-Agent and Server from relayed responses. |
| `core.b2bua.topology_hiding.hide_via` | boolean | `false` | service | live, for new calls | Keep only the top Via in relayed responses. |
| `core.b2bua.topology_hiding.local_domain` | string or none |  | service | live, for new calls | The domain the rewritten headers name, e.g. `sbc.example.com`. Unset, the node's own SIP address. |
| `core.b2bua.topology_hiding.mode` | one of None, Partial, Full | `None` | service | live, for new calls | How much is hidden: `None` (the plain default; nothing below applies), `Partial` or `Full` (the SBC's default). Either of the last two applies the switches below. |

### `[core.b2bua.transfer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.transfer.cleanup_on_failure` | boolean | `true` |  | never read: nothing in the code reads it | Clean up the original dialog when a transfer fails. |
| `core.b2bua.transfer.execute` | boolean | `true` | service | live, for new calls | The node carries out a phone's REFER itself (dials the target, moves the transferred party onto the new leg, parks it for a park code) instead of relaying it to the far phone (`docs/ENTERPRISE_CALLING.md` §3.2). On by default. |
| `core.b2bua.transfer.loop_detection` | boolean | `true` |  | never read: nothing in the code reads it | Detect transfer loops. |
| `core.b2bua.transfer.max_transfer_depth` | integer | `5` |  | never read: range-checked, but chained transfers are never counted | The deepest chain of transfers. |
| `core.b2bua.transfer.policy` | one of Allow, Deny, BlindOnly, AttendedOnly | `Allow` | service | live, for new calls | Which transfers are allowed: `Allow` (the default), `Deny`, `BlindOnly` or `AttendedOnly`. A REFER refused here is answered 403. |
| `core.b2bua.transfer.rate_limit_per_dialog` | integer | `3` | service | live, for new calls | REFERs one dialog may send within the node's rate window (one second unless set) before it is answered 429. Must be above zero unless `policy` is `Deny`. Default: 3 (5 at the SBC). |
| `core.b2bua.transfer.send_notify_progress` | boolean | `true` |  | never read: nothing in the code reads it | Send NOTIFY with the transfer's progress. |
| `core.b2bua.transfer.validate_refer_to` | boolean | `true` |  | never read: nothing in the code reads it | Check the Refer-To URI before forwarding. |

### `[core.b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.b2bua.voicemail_server_uri` | string or none (uri) |  | platform | live | SIP URI of the voicemail server a call forwarded to voicemail is sent to, e.g. `sip:vm@voicemail.local`; only its host is used, with the mailbox as the user part. Unset, a call forwarded to voicemail cannot be placed. |

### `[core]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | restart (not yet live): handed to the registrar and the call handler at startup | The tenant a call or registration is taken to be in when it cannot be resolved to a named one. Default: the nil tenant. |

### `[core.e911]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.e911.trusted_edges` | list of string | `[]` | service | live | Edges whose `X-FCP-Caller-*` and `X-FCP-Client-Address` headers are believed: addresses or CIDR ranges. Empty, none are. |
| `core.e911.vouch_client_address` | boolean | `false` | service | live | Tell the next hop (the call manager) where each caller is, as `X-FCP-Client-Address`. An SBC that fronts phones should: without it the call manager sees only the SBC's own address, and a device that moves cannot be placed by network. Off by default. |

### `[core]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.external_domain` | string | `""` | service | restart (not yet live): the registrar and the sites' link accounts are made with it at startup | The SBC's SIP domain: the realm sites' links register under and the domain the registrar serves. Required; the configuration is reported invalid when empty. |

### `[core.header_manipulation]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.header_manipulation.enabled` | boolean | `false` | service | live | Apply the header manipulation rules. Off by default. |
| `core.header_manipulation.rules` | records | `[]` |  | content: the platform's `header_rules` table, named by trunks: moved there at the node's first start (C9d) | The rules: which messages each matches, and what it adds, replaces, rewrites or removes. |

### `[core.lcr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.lcr.enabled` | boolean | `false` | service | live | Route outbound calls by cost: the routes below, longest prefix first, cheapest trunk first. Off, trunks are chosen by their priority and weight. |
| `core.lcr.load_balance_strategy` | one of LeastCost, RoundRobin, WeightedRandom, LeastConnections | `LeastCost` | service | live | How trunks of equal cost are chosen between: `LeastCost` (the default, ties broken by priority then weight), `RoundRobin`, `WeightedRandom` or `LeastConnections`. |
| `core.lcr.max_failover_attempts` | integer | `2` | service | live | Further trunks tried when one fails a call. `0` uses only the first. Default: 2. |
| `core.lcr.min_asr` | number | `0.0` | service | live | The lowest answer rate (0.0 to 1.0) a trunk may have and still be chosen. 0.0, the default, is no minimum. |
| `core.lcr.quality_window_secs` | integer | `3600` | service | restart (not yet live): the trunk quality tracker is made at startup with its window | Seconds of history each trunk's answer rate is measured over. Default: 3600. |
| `core.lcr.routes` | records | `[]` |  | content: `lcr_routes`, with platform rows (§2.9, C9) | Destination prefixes, each with a trunk and its cost per minute. |

### `[core.metrics]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.metrics.enabled` | boolean | `true` |  | never read: metrics are always collected | Whether metrics are collected. |
| `core.metrics.max_source_ip_entries` | integer | `10000` |  | never read: the runtime metrics are built without per-address tracking | The most source addresses counted. |
| `core.metrics.per_source_ip_metrics` | boolean | `false` |  | never read: the runtime metrics are built without per-address tracking | Count calls and rejections per source address. |
| `core.metrics.per_trunk_metrics` | boolean | `true` | service | restart (not yet live): the trunk quality tracker is made, or not, at startup | Track each trunk's answer rate, call length and post-dial delay, which LCR's `min_asr` and the trunk views use. On by default; LCR turns it on whatever this says. |
| `core.metrics.snapshot_interval_secs` | integer | `60` | service | live | Seconds between snapshots of the SBC's counters (calls a second, calls, registrations) on its admin API (5 to 3600). Default: 60. |

### `[core.nat]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.nat.enable_dtmf` | boolean | `false` | service | restart (not yet live): the media relay is built at startup | Detect and relay DTMF (RFC 2833 and in-band) in the relay. Off by default. |
| `core.nat.enable_srtp` | boolean | `false` |  | never read: only logged: SRTP is used when an offer carries `a=crypto` | Encrypt relayed media with SRTP. |
| `core.nat.enable_transcoding` | boolean | `false` | service | restart (not yet live): the media relay is built at startup | Convert between codecs when the two legs share none, in the relay. Off by default. |
| `core.nat.enabled` | boolean | `true` | service | restart (not yet live): the media relay is built at startup | Relay media through this SBC (with `rewrite_sdp`) and write `external_ip` into SDP. On by default. |
| `core.nat.external_ip` | string or none |  | node | restart (not yet live): the media relay is built at startup and its address handed to the call handler | The public address written into SDP when `enabled`. Unset or empty, the address the node finds for itself. |
| `core.nat.force_rport` | boolean | `true` |  | never read: nothing in the code reads it | Add `rport` to Via (RFC 3581). |
| `core.nat.rewrite_sdp` | boolean | `true` | service | restart (not yet live): the media relay is built at startup | Rewrite SDP to send media through this SBC; needs `enabled`. Off, media flows between the endpoints. On by default. |
| `core.nat.rtp_port_end` | integer | `20000` | node | restart (not yet live): the RTP port range is allocated at startup | Last UDP port of the media relay's range, inclusive. Default: 20000. |
| `core.nat.rtp_port_start` | integer | `10000` | node | restart (not yet live): the RTP port range is allocated at startup | First UDP port of the media relay's range. Default: 10000. |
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
| `core.rate_limit.per_ip.auth_attempts` | table | (see the description) |  | never read: failed authentication is limited by `security.max_auth_failures_per_source` | Failed authentication retries from one source address. |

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
| `core.security.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport's limiter is set once, before the first packet | Messages a second one source address may send the SBC's SIP ports (UDP packets, TCP/TLS/WebSocket frames), dropped unread over it; `0` is no limit. Exempt: `trusted_sources`, `[core.e911] trusted_edges`, every trunk's inbound sources and live cluster members — a carrier or the core behind the SBC passes this rate with ordinary load. Under it, `[core.rate_limit]` counts requests. |
| `core.security.max_tracked_sources` | integer | `100000` |  | never read: range-checked, but nothing is sized by it | The most source addresses tracked for limits. |
| `core.security.max_uri_length` | integer | `2048` |  | never read: range-checked, but no URI length is ever compared with it | The longest URI accepted, in bytes. |
| `core.security.media_acl` | any |  |  | never read: checked, but no media is filtered by address | A separate address list for media. |
| `core.security.signaling_acl` | records | `{"default_action":"Allow","rules":[]}` |  | content: access rules for the SBC in `sip_source_rules`, at System › Sign-in security: moved there at the node's first start (C9d2) | Addresses and ranges allowed or denied at the SIP ports, first match wins, and the action when none matches. |
| `core.security.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`. |
| `core.security.validate_source_ip` | boolean | `true` |  | never read: the source address is never compared with Via or Contact | Check that a message's source address matches its Via and Contact. |

### `[core.siprec]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.siprec.include_metadata` | boolean | `true` |  | never read: the SIPREC metadata is always sent | Include call metadata in SIPREC sessions. |
| `core.siprec.local_capture_enabled` | boolean | `false` | service | restart (not yet live): the recorder and local capture are made at startup and handed to the call hooks | Also record calls the policy selects to files on this node, through the media relay. Off by default. |
| `core.siprec.policy` | one of None, All, Selective | `None` | service | restart (not yet live): the recorder and local capture are made at startup and handed to the call hooks | Which calls are recorded: `None` (the default), `All`, or `Selective` by `rules`. |
| `core.siprec.recording_dir` | string (path) | `./recordings` | node | restart (directory): the recorder and local capture are made at startup and handed to the call hooks | Where local recordings are written. Default: `./recordings`. |
| `core.siprec.recording_format` | string | `wav` | service | restart (not yet live): the recorder and local capture are made at startup and handed to the call hooks | Format of local recordings: `wav` (the default) or `opus`. |
| `core.siprec.rules` | records | `[]` |  | content: the platform's `siprec` table: moved there at the SBC's first start (C9d3) | Which calls are recorded when `policy` is `Selective`: by caller, callee, trunk and direction. |
| `core.siprec.servers` | records | `[]` |  | content: the platform's `siprec` table: moved there at the SBC's first start (C9d3) | The SIPREC recording servers calls are sent to, by priority. |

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
| `core.storage.cdr.dead_letter_days` | integer | `30` | service | restart (not yet live): the spool and its shipper are started with it | Days the spool keeps records nothing could store before removing them, since they may name people an erasure has to reach. Default: 30. |
| `core.storage.cdr.fsync_interval_ms` | integer | `100` | service | restart (not yet live): the spool and its shipper are started with it | Milliseconds between syncs of the open spool segment to disk. Default: 100. |
| `core.storage.cdr.segment_bytes` | integer | `16777216` | service | restart (not yet live): the spool and its shipper are started with it | Bytes a spool segment holds before a new one is started. Default: 16 MiB. |
| `core.storage.cdr.ship_batch` | integer | `200` | service | restart (not yet live): the spool and its shipper are started with it | Records shipped per batch. Default: 200. |
| `core.storage.cdr.sink` | one of local, stream | `local` | service | restart (not yet live): the shipper is started at startup | Where records ship: `local` (the default), the node's own database; `stream`, the Redis stream an `fcp-jobs` processor reads, which needs `spool_dir`. |
| `core.storage.cdr.spool_dir` | string or none (path) |  | node | restart (not yet live): the spool is opened at startup | Where records are spooled before they ship. Unset, records go straight to the processor on a task each and are lost if it refuses them; set it on any node whose records matter. |

### `[core.storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.storage.database_url` | string (url) | secret |  | bootstrap | The PostgreSQL database, when `enabled`. Default: `postgresql://localhost/fcp`. |
| `core.storage.enabled` | boolean | `false` |  | bootstrap | Use the database: CDRs are stored or shipped, and trunks and the shared sections are read from it. Off (the default), the SBC runs on its file alone and keeps no records. |
| `core.storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica is set up with it when the pool is made | Replication lag in seconds beyond which reads go back to the primary; also the read-after-write window. Default: 5. |
| `core.storage.read_replica_url` | string or none (url) | secret |  | bootstrap | A streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. Unset, every read goes to the primary (`docs/MULTI_REGION.md`). |

### `[core]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `core.tls_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | Address SIP over TLS listens on, e.g. `0.0.0.0:5061`. Unset, no TLS listener. `--tls-bind` wins over it. |
| `core.tls_cert` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | PEM certificate chain the TLS and WSS listeners present. `--tls-cert` wins over it. |
| `core.tls_key` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | PEM private key for `tls_cert`. `--tls-key` wins over it. |
| `core.transports` | list of one of Udp, Tcp, Tls, Ws, Wss | `["Udp","Tcp"]` |  | never read: UDP and TCP are always served on `--bind`; TLS, WS and WSS by their own binds | Transports the SBC was to enable. Only checked to be non-empty. |
| `core.trunks` | records | `[]` |  | content: the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a) | The carriers' trunks this SBC routes to and takes calls from. |
| `core.ws_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | Address SIP over WebSocket listens on, e.g. `0.0.0.0:5080`. Unset, no WS listener. `--ws-bind` wins over it. |
| `core.wss_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | Address SIP over secure WebSocket listens on, e.g. `0.0.0.0:5081`; needs `tls_cert` and `tls_key`. Unset, no WSS listener. `--wss-bind` wins over it. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis: cluster membership, the service beacon that lists this node on the Services page, and the sign-in security blocks shared across nodes. Unset, the node is neither a member nor listed. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.drain_wait_secs` | integer | `0` | service | live | Seconds a drain waits for the calls this node is carrying before it ends what is left with a BYE that says why. Zero — the default — is what the SBC always did: it stops where it stands. |
| `service.node_id` | string | `sbc-<random UUID>` |  | bootstrap | This node's id: in cluster membership, in the drain's events, on the calls it carries and on the trunks it registers — one id, the same everywhere (`docs/DEPLOYMENT_GAPS.md` §1.2). `sbc-<uuid>`, fresh per run, when unset. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

## call-manager


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live, for new calls | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live, for new calls | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live, for new calls | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live, for new calls | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live, for new calls | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live, for new calls | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live, for new calls | Seconds to put in `Retry-After` when refusing. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.cloud_edge_uri` | string or none (uri) |  | platform | live | The cloud's edge (its SBC) as a SIP URI, at a call manager of the cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a hybrid site serves is sent there. Unset, such a call is rung here, where nothing answers it. |
| `b2bua.conference_migration` | boolean | `true` | service | live, for new calls | When a conference node drains, carry out the REFER it sends on a conference call: a new leg to the node it names, the caller re-INVITEd, the old leg dropped. Off, the REFER is refused 603 and the caller is hung up when the node finishes draining. On by default. |
| `b2bua.conference_node_capacity` | integer | `0` | service | live, for new calls | Participants one conference node hosts for a room before new joiners are placed on another node (cascaded mixing); read by the call manager with cluster membership. `0`, the default, keeps every room on one node. |
| `b2bua.conference_server_uri` | string or none (uri) |  | platform | live | SIP URI of the conference server a call to a meeting's room number is sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is reached only through cluster placement. |
| `b2bua.conference_webinar_stage_share` | integer | `50` | service | live, for new calls | Percent of `conference_node_capacity` a webinar's stage node takes of its attendees before the rest go to edge nodes (`docs/WEBINARS.md` §2.7). Default: 50. |

### `[b2bua.forking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.forking.deduplicate_provisionals` | boolean | `true` | service | live, for new calls | Relay one of each provisional response (such as 180 Ringing) from forked legs, not one per leg. On by default. |
| `b2bua.forking.early_media_policy` | one of FirstOnly, None | `FirstOnly` | service | live, for new calls | Early media from forked legs: `FirstOnly` (the default) relays the first leg's; `None` relays none. |
| `b2bua.forking.max_parallel_legs` | integer | `10` | service | live, for new calls | The most legs one call rings at once. Default: 10. |
| `b2bua.forking.mode` | one of Single, Parallel, Sequential | `Single` |  | never read: ring groups and hunt groups choose their own forking | Forking mode: `Single`, `Parallel` or `Sequential`. |
| `b2bua.forking.propagate_cancel` | boolean | `true` |  | never read: the other legs are always cancelled | CANCEL the other legs when one answers. |
| `b2bua.forking.timeout` | integer | `30` | service | live, for new calls | Seconds to wait for any leg to answer before giving up, unless the call sets its own. Default: 30. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.insert_record_route` | boolean | `true` |  | never read: Record-Route is added to a response whenever it lacks one | Whether to insert Record-Route headers. |
| `b2bua.max_extension_digits` | integer | `6` | service | live, for new calls | The longest dialed string, in digits, taken as an extension; a longer all-digit string is normalized to E.164 as a phone number. Default: 6. |
| `b2bua.max_forwards` | integer | `70` |  | never read: requests always carry Max-Forwards: 70 | Max-Forwards for outbound requests (RFC 3261 §8.1.1.6). |

### `[b2bua.media_anchoring]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.media_anchoring.anchor_for_dtmf` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when DTMF must be heard, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_nat` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when NAT is detected, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_recording` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the call is recorded, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_transcoding` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the legs share no codec, in `Conditional` mode. |
| `b2bua.media_anchoring.mode` | one of Never, Always, Conditional | `Conditional` | service | live, for new calls | `Always` relays every call's media through this node (the SBC's default); `Never` never does, so its calls cannot be recorded here; `Conditional` (the plain default) decides per call. |
| `b2bua.media_anchoring.rewrite_sdp_connection` | boolean | `true` |  | never read: an anchored call's SDP is always rewritten | Rewrite SDP's c= line to the relay. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.relay_provisional_responses` | boolean | `true` |  | never read: provisional responses are always relayed | Whether to relay provisional (1xx) responses to the caller. |

### `[b2bua.session_timer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.session_timer.enabled` | boolean | `false` | service | live, for new calls | Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`) even when neither side asked for them, so a call whose far end vanished is ended. Off in the plain defaults; on in the SBC's. |
| `b2bua.session_timer.min_se_secs` | integer | `90` | service | live, for new calls | The shortest session interval accepted, in seconds (90 to 7200): a request asking for less is answered 422 with this as `Min-SE`. Default: 90. |
| `b2bua.session_timer.session_expires_secs` | integer | `1800` | service | live, for new calls | The session interval in seconds the node answers with when the caller asks for none or a longer one (90 to 86,400). Default: 1800. |

### `[b2bua.topology_hiding]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.topology_hiding.custom_user_agent` | string or none |  | service | live, for new calls | A Server header put in their place when `hide_user_agent` is on. Unset, none. |
| `b2bua.topology_hiding.hide_contact` | boolean | `false` | service | live, for new calls | Replace a relayed Contact with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_record_route` | boolean | `false` | service | live, for new calls | Replace relayed Record-Route headers with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_user_agent` | boolean | `false` | service | live, for new calls | Remove User-Agent and Server from relayed responses. |
| `b2bua.topology_hiding.hide_via` | boolean | `false` | service | live, for new calls | Keep only the top Via in relayed responses. |
| `b2bua.topology_hiding.local_domain` | string or none |  | service | live, for new calls | The domain the rewritten headers name, e.g. `sbc.example.com`. Unset, the node's own SIP address. |
| `b2bua.topology_hiding.mode` | one of None, Partial, Full | `None` | service | live, for new calls | How much is hidden: `None` (the plain default; nothing below applies), `Partial` or `Full` (the SBC's default). Either of the last two applies the switches below. |

### `[b2bua.transfer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.transfer.cleanup_on_failure` | boolean | `true` |  | never read: nothing in the code reads it | Clean up the original dialog when a transfer fails. |
| `b2bua.transfer.execute` | boolean | `true` | service | live, for new calls | The node carries out a phone's REFER itself (dials the target, moves the transferred party onto the new leg, parks it for a park code) instead of relaying it to the far phone (`docs/ENTERPRISE_CALLING.md` §3.2). On by default. |
| `b2bua.transfer.loop_detection` | boolean | `true` |  | never read: nothing in the code reads it | Detect transfer loops. |
| `b2bua.transfer.max_transfer_depth` | integer | `5` |  | never read: range-checked, but chained transfers are never counted | The deepest chain of transfers. |
| `b2bua.transfer.policy` | one of Allow, Deny, BlindOnly, AttendedOnly | `Allow` | service | live, for new calls | Which transfers are allowed: `Allow` (the default), `Deny`, `BlindOnly` or `AttendedOnly`. A REFER refused here is answered 403. |
| `b2bua.transfer.rate_limit_per_dialog` | integer | `3` | service | live, for new calls | REFERs one dialog may send within the node's rate window (one second unless set) before it is answered 429. Must be above zero unless `policy` is `Deny`. Default: 3 (5 at the SBC). |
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
| `calls.enable_sdp` | boolean | `true` | service | restart (not yet live): the media profile is set on the handler at startup | Let the node build an audio SDP of its own for the answers it makes when the media engine has none to give. Off, it falls back to a bare SDP or none. |
| `calls.max_concurrent_calls` | integer or none |  | service | live | Maximum concurrent calls. Until v0.25.207 this was parsed and never enforced; a node that sets it now means it, and the limit is read as `[admission] max_concurrent_calls`. Unset is no limit. |

### `[cdr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr.dead_letter_days` | integer | `30` | service | restart (not yet live): the spool and its shipper are started with it | Days the spool keeps records nothing could store before removing them, since they may name people an erasure has to reach. Default: 30. |
| `cdr.fsync_interval_ms` | integer | `100` | service | restart (not yet live): the spool and its shipper are started with it | Milliseconds between syncs of the open spool segment to disk. Default: 100. |
| `cdr.segment_bytes` | integer | `16777216` | service | restart (not yet live): the spool and its shipper are started with it | Bytes a spool segment holds before a new one is started. Default: 16 MiB. |
| `cdr.ship_batch` | integer | `200` | service | restart (not yet live): the spool and its shipper are started with it | Records shipped per batch. Default: 200. |
| `cdr.sink` | one of local, stream | `local` | service | restart (not yet live): the shipper is started at startup | Where records ship: `local` (the default), the node's own database; `stream`, the Redis stream an `fcp-jobs` processor reads, which needs `spool_dir`. |
| `cdr.spool_dir` | string or none (path) |  | node | restart (not yet live): the spool is opened at startup | Where records are spooled before they ship. Unset, records go straight to the processor on a task each and are lost if it refuses them; set it on any node whose records matter. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.call_ttl_secs` | integer | `7200` | service | restart (not yet live): cluster membership and the registries are started with it | Seconds the cluster remembers which node holds a call, at most. Default: 7200 (two hours). |
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `[storage] redis_url`, so placement, drain, leases and the other nodes see this one. Off by default. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): cluster membership and the registries are started with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): cluster membership and the registries are started with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.lease_settle_secs` | integer | `5` | service | live | Seconds between the ticks that give back the leases of calls that have ended and push out the expiry of the ones still up. |
| `cluster.lease_tenant_calls` | boolean | `true` | service | restart (counting): how calls are counted is chosen at startup | Count each tenant's concurrent calls across the cluster, by a lease per call in Redis, rather than on this node alone (`docs/CAPACITY_AND_SURVIVABILITY.md` §7). A tenant's `max_concurrent_calls` is a contract with the platform, so this is on wherever there is a cluster to count across; turning it off leaves the per-node count phase 1 shipped. Redis being unreachable falls back to that count by itself. |
| `cluster.lease_trunk_channels` | boolean | `true` | service | restart (counting): how calls are counted is chosen at startup | Count each trunk's channels across the cluster, rather than on this node alone (`docs/CAPACITY_AND_SURVIVABILITY.md` §7). A carrier sells channels to the platform; counted per node, a two-node cluster offers a trunk twice them. Redis being unreachable falls back to the per-node count by itself. |
| `cluster.lease_ttl_secs` | integer | `60` | service | restart (not yet live): cluster membership and the registries are started with it | Seconds a call's leases stand without their node refreshing them: the tenant's and the trunk's places, a user's call (call waiting, `max_calls`) and a shared line's appearance. A node killed mid-call cannot give its leases back, so this is how long its calls go on counting — a user who takes one call at a time is busy for it (`docs/DEEP_TESTING.md` D5). Each is refreshed every quarter of it. Default: 60. |
| `cluster.redis_circuit_breaker_cooldown_secs` | integer | `30` | service | restart (not yet live): cluster membership and the registries are started with it | Seconds the node leaves Redis alone after too many failures before it tries once more. |
| `cluster.redis_circuit_breaker_threshold` | integer | `5` | service | restart (not yet live): cluster membership and the registries are started with it | Redis failures in a row after which the node stops asking Redis for `redis_circuit_breaker_cooldown_secs` (with `enabled`). |
| `cluster.region` | string or none |  | node | restart (not yet live): cluster membership and the registries are started with it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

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
| `events.use_redis` | boolean | `false` | service | restart (store): the event bus is built at startup | Publish events on the cluster's Redis (`fcp:events` and `fcp:event_stream`) for the events server and `fcp-jobs` to read. Needs `[storage] redis_url`. |
| `events.webhooks` | records | secret |  | content: platform webhooks, the `webhook_endpoints` table (§2.9, C9) | Platform webhooks: URLs the node posts its events to, each with a filter and an optional signing secret. |

### `[header_manipulation]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `header_manipulation.enabled` | boolean | `false` | service | live | Apply the header manipulation rules. Off by default. |
| `header_manipulation.rules` | records | `[]` |  | content: the platform's `header_rules` table, named by trunks: moved there at the node's first start (C9d) | The rules: which messages each matches, and what it adds, replaces, rewrites or removes. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.api_token` | string or none | secret | service | live | Bearer token for the HTTP API's protected routes, also taken as `?token=` by the wallboard WebSocket. Required with a non-loopback `bind_address`. |
| `http.bind_address` | string (address) | `127.0.0.1:8084` | node | restart (not yet live): the socket is bound at startup | Where the node's HTTP API listens: health, status, calls, drain. Loopback by default; a non-loopback bind needs `api_token`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[media]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `media.codecs` | list of string | `["PCMU","PCMA"]` |  | never read: the codecs offered are the media engine's, answered from each leg's SDP | Codecs the node was to offer; never read. |
| `media.enable_recording` | boolean | `false` | service | restart (not yet live): the media manager, its recorder, prompts and TTS are made at startup | Record every call this node anchors, through the tenant's consent step: the `platform` source (`docs/COMPLIANCE_FOLLOWUPS.md` §8.1). |
| `media.hold_music` | boolean | `true` | service | restart (not yet live): the media manager, its recorder, prompts and TTS are made at startup | Holds answered by the node, with music played into the held leg — the holder's choice, the tenant's hold-music prompt, or the built-in default written to `prompts_dir` at startup. On, every call is anchored; off, holds are passed to the far phone (`docs/ENTERPRISE_CALLING.md` §3.3). |
| `media.prompts_dir` | string (path) | `/tmp/fcp/audio/prompts` | node | restart (directory): the media manager, its recorder, prompts and TTS are made at startup | Where prompts' audio is played from: each tenant's under a directory of its own, written by the admin into its `prompts_dir`, so the two are one directory. The built-in hold music is written here at startup. |
| `media.public_ip` | string or none |  | node | restart (socket): the media manager, its recorder, prompts and TTS are made at startup | The address phones send media to, put in this node's SDP. Needed behind NAT or in Docker; unset, `[sip] local_ip` or the detected address. |
| `media.recording_dir` | string (path) | `./recordings` | node | restart (directory): the media manager, its recorder, prompts and TTS are made at startup | Where call recordings are written: under it, each tenant's calls by day. |
| `media.rtp_port_end` | integer | `20000` | node | restart (not yet live): the RTP port range is allocated at startup | The last port of this node's RTP range. |
| `media.rtp_port_start` | integer | `10000` | node | restart (not yet live): the RTP port range is allocated at startup | The first port of this node's RTP range. |
| `media.tts_cache_dir` | string (path) | `/tmp/fcp/tts_cache` | node | restart (directory): the media manager, its recorder, prompts and TTS are made at startup | Where the speech the node has made is kept, to be played again without being made again. |
| `media.tts_engine` | string or none |  | service | restart (not yet live): the media manager, its recorder, prompts and TTS are made at startup | A local text-to-speech engine, e.g. `kokoro`, run by `tts_python`, used when `tts_remote_url` is unset. With neither, the node has no speech. |
| `media.tts_python` | string or none (path) |  | node | restart (not yet live): the media manager, its recorder, prompts and TTS are made at startup | The Python interpreter that runs the local engine, e.g. `.venv/bin/python3`. |
| `media.tts_remote_token` | string or none | secret | platform | restart (not yet live): the media manager, its recorder, prompts and TTS are made at startup | Bearer token for `tts_remote_url`. |
| `media.tts_remote_url` | string or none (url) |  | platform | restart (not yet live): the media manager, its recorder, prompts and TTS are made at startup | The shared `fcp-tts-server`. Set, speech is made there rather than by a local engine. |
| `media.tts_voice` | string or none |  | service | restart (not yet live): the media manager, its recorder, prompts and TTS are made at startup | The voice speech is made in when a prompt names none, e.g. `af_heart` for Kokoro. |
| `media.voicemail_greetings_dir` | string or none (path) |  | node | restart (directory): the media manager, its recorder, prompts and TTS are made at startup | Where the mailboxes' greetings are, shared with the admin and the voicemail server: what a caller hears is played from here, and greetings recorded from `*98` and personalized greetings are written here (#343). Unset, `/var/fcp/voicemail/greetings`. |
| `media.voicemail_recordings_dir` | string or none (path) |  | node | restart (directory): the media manager, its recorder, prompts and TTS are made at startup | Where the voicemail server keeps its messages, when this node's `*98` plays and deletes them (`docs/DEEP_TESTING.md` D8): a message is read only from here or `recording_dir`. |

### `[pbx]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.cmc` | records | (see the description) |  | content: the `cmc` rule of `account_code_policies` and the `client_matter_codes` table, in the node's default tenant: moved there at the node's first start (C9c2) | Client matter codes: which calls ask for one, and which are valid. |
| `pbx.enabled` | boolean | `true` | service | restart (not yet live): the PBX features are built at startup | The PBX features: feature codes, hunt groups, parking, pickup, intercom, client matter and authorization codes. On by default. |
| `pbx.fac` | records | (see the description) |  | content: the `fac` rule of `account_code_policies` and the `authorization_codes` table (codes sealed), in the node's default tenant: moved there at the node's first start (C9c2) | Forced authorization codes: which calls need one, and which are valid. |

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
| `pbx.groups_sync_secs` | integer | `30` | service | live | How often a node reads every tenant's hunt and pickup groups from the database again (`docs/CONFIGURATION_IN_DATABASE.md` C9c), in seconds. |
| `pbx.hoteling_sweep_secs` | integer | `60` | service | live | How often a node ends the hoteling sessions that have run out (`docs/ENTERPRISE_CALLING.md` §3.8), in seconds. |
| `pbx.hunt_groups` | records | `{}` |  | content: the `hunt_groups` table, in the group's `tenant` or the node's default tenant: moved there at the node's first start (C9c) | Hunt groups kept in the file, by extension (e.g. `"5000"`). |

### `[pbx.parking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.parking.enabled` | boolean | `false` | service | restart (not yet live): the parking timeout sweep is started at startup | Run the sweep that times parked calls out, every lot's. Off — the default — a parked call waits until it is retrieved or hangs up. |
| `pbx.parking.orbit_end` | integer | `720` | service | live | The last slot of the node's lot. |
| `pbx.parking.orbit_start` | integer | `701` | service | live | The first slot of the node's lot. |
| `pbx.parking.timeout_seconds` | integer | `60` | service | live | Seconds a call parked in the node's lot waits before it times out. |

### `[pbx]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pbx.pickup_groups` | records | `{}` |  | content: the `pickup_groups` table, in the node's default tenant: moved there at the node's first start (C9c) | Pickup groups kept in the file, by name. |

### `[presence]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `presence.auto_phone_state` | boolean | `true` | service | live | Show a person as on the phone while they are in a call. Default: on. |
| `presence.cleanup_interval_secs` | integer | `60` | service | live | Seconds between sweeps of expired watchers and publications. Default: 60. |
| `presence.composition_enabled` | boolean | `false` | service | live | Compose one presence from all of a person's devices' publications. Default: off. |
| `presence.default_subscription_expiry_secs` | integer | `3600` | service | live | Seconds a subscription lasts when the SUBSCRIBE names no expiry. Default: 3600. |
| `presence.enabled` | boolean | `false` | service | restart (not yet live): the presence service is started at startup | Run the presence service on this node: SUBSCRIBE and PUBLISH are answered and watchers notified. Off by default. |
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
| `push.apns` | records | secret |  | content: the platform's `push_apps`, keys sealed, at System › Push Apps (C9e) | Apple's push service, one entry per team. |
| `push.fcm` | records | secret |  | content: the platform's `push_apps`, keys sealed, at System › Push Apps (C9e) | Google's, one entry per project. |
| `push.max_expires` | integer or none |  | platform | live | The longest a push binding is kept (seconds): its app re-registers when it runs, and is woken when a call needs it. Seven days unless set. |
| `push.payload` | one of full, minimal | `full` | platform | live | What a call's push says about the caller: `full` (name and number) or `minimal` (only the call). |
| `push.relay` | records | secret |  | content: the platform's `push_apps`, its token sealed, at System › Push Apps (C9e) | A site's: no keys here, each push sent up the site's link for the cloud to send. The apps above are listed without their keys. |

### `[queue]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `queue.auto_pause_resume_secs` | integer | `0` | service | live | Seconds a paused agent stays paused before being resumed. Zero — the default — resumes only by hand. |
| `queue.default_max_concurrent_calls` | integer | `1` | service | live | Calls an agent takes at once, unless their own setting says otherwise. Default: 1. |
| `queue.default_tenant_id` | string or none |  |  | never read: a queue's calls are in the call manager's `[service] default_tenant_id` | The tenant of the queues' own calls and events; never read. |
| `queue.enabled` | boolean | `false` | service | restart (not yet live): the queue system is started at startup | Run the queue system on this node. Off by default. |
| `queue.max_no_answer` | integer | `3` | service | live | Calls in a row an agent may leave unanswered before being set away. Zero never sets them away. |
| `queue.max_ring_time_secs` | integer | `20` | service | live | Seconds an agent's phone rings before the next agent is tried. |
| `queue.max_wrap_up_extensions` | integer | `3` | service | live | Times an agent may extend their wrap-up after one call. |
| `queue.queue_audio_dir` | string or none (path) |  | node | restart (directory): the queue announcements and music are loaded at startup | Where the queues' audio prompts are (WAV, 8 kHz mono 16-bit). Unset, no position is announced, whatever a queue's `announce_position` says. |
| `queue.queues` | records | `{}` |  | content: the `queue_configs` table, in the node's default tenant: moved there at the node's first start (C9b) | Queues kept in the file, by name, beside those made on the admin API. |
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
| `registrar.cache_ttl_secs` | integer | `30` | service | restart (not yet live): the registration cache is made at startup with its TTL | Seconds a registration lookup is kept before the store is read again (`docs/MULTI_REGION_FOLLOWUPS.md` §2.1, phase 2). Zero reads the store on every lookup, as this node did before the cache. A REGISTER or deregistration this node handles is seen by its next lookup whatever the TTL. One another node handles is seen when its registration event arrives — which needs `[events] use_redis`, and in another region the events server's bridge — and within the TTL at the latest when no event does: a standalone `fcp-registrar` publishes none, so behind one this is how long a phone that has just registered can go unfound here. |
| `registrar.default_expires` | integer | `3600` |  | never read: the expiry is the device's, within siphon-rs's limits | Registration expiry in seconds when a REGISTER names none; never read. |
| `registrar.digest_uri_check` | boolean | `true` | service | live | Whether a digest must be signed for the Request-URI it arrives on (RFC 3261 §22.4). On, one signed for another URI is answered `400`; off, it is logged and accepted — for a client or a proxy on the way that signs another form of the address (SIPp signs `sip:<host>:<port>` unless given `-auth_uri`). |
| `registrar.domain_aliases` | list of string | `[]` | platform | live | Domains that name the same place, e.g. `["fcp.local", "192.168.1.225", "pbx.example.com"]`: a lookup of `alice@192.168.1.225` also finds `alice@fcp.local` and `alice@pbx.example.com`. Empty, each domain stands alone. |
| `registrar.enabled` | boolean | `true` | node | restart (not yet live): the registrar is started or not at startup | Run the SIP registrar on this node. Off, it takes no REGISTERs and, with `[[trunks]]`, runs as a session manager. |
| `registrar.max_expires` | integer | `86400` |  | never read: the expiry is the device's, within siphon-rs's limits | The longest registration granted, in seconds; never read. |
| `registrar.min_expires` | integer | `60` |  | never read: the expiry is the device's, within siphon-rs's limits | The shortest registration granted, in seconds; never read. |
| `registrar.provisioning_url` | string or none (url) |  | platform | live | Where the admin is, e.g. `https://pbx.example.com`: told to every phone a REGISTER succeeds for in `X-FCP-Provisioning-Url`, so the softphone finds its settings and branding (`docs/SOFTPHONE.md` §2.5). Unset, the header is not sent. |
| `registrar.realm` | string | `fcp.local` | platform | live | The SIP realm digests are made in; the platform's, set once (`docs/SINGLE-NODE-SETUP.md`). |

### `[routing]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `routing.hot_reload` | boolean | `false` | service | restart (not yet live): the routing service is made at startup | Read `rules_file` again when it changes on disk. |
| `routing.rules_file` | string or none (path) |  | node | restart (not yet live): the routing service is made at startup | The node's own routing policies, a YAML file. Unset, no policy rules are applied from a file. |

### `[security]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `security.acl` | records | `{"default_action":"Allow","rules":[]}` |  | content: access rules for the call manager in `sip_source_rules`, at System › Sign-in security: moved there at the node's first start (C9d2) | Addresses this node answers at all. Empty rules with an `Allow` default — which is the default — refuse nobody. |
| `security.malformed_policy` | one of drop, log_and_drop | `log_and_drop` | service | live | What to do with a message that is not SIP: `log_and_drop` — the default — or `drop`, which leaves the log out of it. |
| `security.max_invite_cps_per_source` | integer | `20` | service | live | Calls per second one source address may start. Zero is no limit. The default bounds a flood without refusing anything a working deployment does: a busy office behind one NAT peaks at a few calls a second, and this is several times that. A carrier trunk that legitimately exceeds it is either listed in `[e911] trusted_edges`, which is exempt, or given a higher limit here. Every INVITE counts, before anything is checked of it: a call challenged under `[registrar] auth_invites` costs two, the challenged attempt and the retry with credentials. Not counting an INVITE that carries credentials would mean checking them first, a database read for every packet of a flood. Default: 20. |
| `security.max_message_bytes` | integer | `65536` | service | live | The largest SIP message this node will look at. A datagram larger than this is dropped before it is parsed. In bytes, 1 to 1,048,576; default 65,536. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | restart (not yet live): handed to every component at startup | The tenant a request names none of is taken to be in: a phone whose registration or call carries no tenant, and the node's own queues, PBX features and HTTP routes. The nil tenant when unset. |
| `service.drain_wait_secs` | integer | `0` | service | live | How long a drain waits for the calls this node is carrying before it ends what is left (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). Zero — the default — is the behaviour every node had before there was a drain: SIGTERM stops the node where it stands. |
| `service.node_id` | string | `cm-<random UUID>` |  | bootstrap | This node's id: in cluster membership, on the calls it carries and on the Services page. `cm-<uuid>`, fresh per run, when unset. |
| `service.service_type` | string | `call-manager` |  | bootstrap | The kind of service this node is in cluster membership, `call-manager`: the admin finds call managers by it, so leave it unset. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.auth_block_secs` | integer | `900` | service | live | How long a source that failed authentication too often is blocked, in seconds (1 to 86,400). |
| `sip.local_ip` | string or none |  | node | restart (socket): the transports, the UAC and the local URI are built at startup with it | The address this node puts in its SIP address, Contact and Via, and advertises to the cluster. Unset with `udp_bind` on every interface, it is detected from the host, and `[media] public_ip` takes it too when that is unset. |
| `sip.local_uri` | string or none (uri) |  | node | restart (socket): the local URI is built into the handler and the UAC at startup | This node's own SIP address, in the requests it sends. Unset, it is made from `local_ip` (or the bind address) and `udp_bind`'s port. |
| `sip.max_auth_failures_per_source` | integer | `20` | service | live | Failed digest authentications from one source address within a minute before it is blocked for `auth_block_secs`: nothing from it is read until the block ends. Only wrong credentials answering a challenge this node issued count, and never from a source exempt from `max_messages_per_source`. `0` blocks nobody (`docs/EDGE_SECURITY.md` §2.8). |
| `sip.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport takes its per-source limit once | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.sips_bind` | string (address) | `0.0.0.0:5061` | node | restart (socket): the socket is bound at startup | SIP over TLS: where it listens once `tls_cert_path` and `tls_key_path` are set; without them there is no TLS listener. |
| `sip.tcp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over TCP: where it listens. |
| `sip.tls_ca_path` | string or none (path) |  | node | restart (not yet live): the TLS client configuration is loaded into the transport at startup | A CA certificate (PEM) trusted for the TLS connections this node opens — a trunk to a cloud SBC whose certificate is not from a public CA (`docs/HYBRID_CONTROL_PLANE.md` §3.6) — beside the system's roots. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The SIP listener's TLS certificate (PEM), for `sips_bind` and `wss_bind`. |
| `sip.tls_key_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The SIP listener's TLS private key (PEM), for `sips_bind` and `wss_bind`. |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over UDP: where it listens. Its port is also the one the node puts in its own SIP address. |
| `sip.ws_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. Needs `tls_cert_path` and `tls_key_path`. |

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
| `storage.acquire_timeout_secs` | integer | `5` | node | restart (pool): the pool is made at startup | Seconds a request waits for a database connection before it fails. A REGISTER or an INVITE that waits longer has been given up on by the phone. Default: 5. |
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the read replica is set up with it at startup | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis, e.g. `redis://redis:6379`: cluster membership and leases, the event bus under `[events] use_redis`, the service beacon, and registrations under `registration_backend = "redis"`. |
| `storage.registration_backend` | string or none |  | service | restart (store): the registration store is chosen at startup | Where registrations are kept: `redis` keeps them in `redis_url`'s Redis and everything else in PostgreSQL. Unset, or `redis` without a `redis_url`, they are in PostgreSQL. |

### `[stt]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `stt.language` | string | `en-US` | service | restart (not yet live): the recognizer is made at startup with it | The language a recognition is in when it names none, e.g. `en-US`. |
| `stt.provider` | records | secret |  | content: a speech account, `speech_accounts` as a platform row (§2.9, C9) | The engine and its account: `type` is `deepgram`, `openai`, `local` (faster-whisper in a Python worker) or `remote` (the shared `fcp-tts-server`), with its key, model or URL. |

### `[trunk_routing]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `trunk_routing.refresh_secs` | integer | `60` | service | restart (not yet live): the trunk refresh task is started with it | Seconds between re-reads of the tenants' trunks when nothing has told the node they changed. `system.config_changed` from the API is the fast path; this is the backstop, for a node that missed it. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `trunks` | records | `[]` |  | content: the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a) | Platform trunks kept in the file. With trunks here and `[registrar] enabled = false`, the node runs as a session manager. |

## conference


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live, for new calls | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live, for new calls | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live, for new calls | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live, for new calls | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live, for new calls | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live, for new calls | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live, for new calls | Seconds to put in `Retry-After` when refusing. |

### `[ai]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `ai.api_key` | string or none | secret | service | live | The AI service's API key (forge-engine also reads `FORGE_AI_API_KEY` when it recovers a session). |
| `ai.enabled` | boolean | `false` | service | live | Allow AI participants in rooms. Off by default. |
| `ai.endpoint` | string or none (url) |  | service | live | Another endpoint than the AI service's default. |
| `ai.instructions` | string or none |  | service | live | System instructions for the AI's behaviour; unset, the model's own. |
| `ai.model` | string | `gpt-4o-realtime-preview` | service | live | The AI model. Default: `gpt-4o-realtime-preview`. |
| `ai.voice` | string | `alloy` | service | live | The voice the AI speaks in. Default: `alloy`. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.cloud_edge_uri` | string or none (uri) |  | platform | live | The cloud's edge (its SBC) as a SIP URI, at a call manager of the cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a hybrid site serves is sent there. Unset, such a call is rung here, where nothing answers it. |
| `b2bua.conference_migration` | boolean | `true` | service | live, for new calls | When a conference node drains, carry out the REFER it sends on a conference call: a new leg to the node it names, the caller re-INVITEd, the old leg dropped. Off, the REFER is refused 603 and the caller is hung up when the node finishes draining. On by default. |
| `b2bua.conference_node_capacity` | integer | `0` | service | live, for new calls | Participants one conference node hosts for a room before new joiners are placed on another node (cascaded mixing); read by the call manager with cluster membership. `0`, the default, keeps every room on one node. |
| `b2bua.conference_server_uri` | string or none (uri) |  | platform | live | SIP URI of the conference server a call to a meeting's room number is sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is reached only through cluster placement. |
| `b2bua.conference_webinar_stage_share` | integer | `50` | service | live, for new calls | Percent of `conference_node_capacity` a webinar's stage node takes of its attendees before the rest go to edge nodes (`docs/WEBINARS.md` §2.7). Default: 50. |

### `[b2bua.forking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.forking.deduplicate_provisionals` | boolean | `true` | service | live, for new calls | Relay one of each provisional response (such as 180 Ringing) from forked legs, not one per leg. On by default. |
| `b2bua.forking.early_media_policy` | one of FirstOnly, None | `FirstOnly` | service | live, for new calls | Early media from forked legs: `FirstOnly` (the default) relays the first leg's; `None` relays none. |
| `b2bua.forking.max_parallel_legs` | integer | `10` | service | live, for new calls | The most legs one call rings at once. Default: 10. |
| `b2bua.forking.mode` | one of Single, Parallel, Sequential | `Single` |  | never read: ring groups and hunt groups choose their own forking | Forking mode: `Single`, `Parallel` or `Sequential`. |
| `b2bua.forking.propagate_cancel` | boolean | `true` |  | never read: the other legs are always cancelled | CANCEL the other legs when one answers. |
| `b2bua.forking.timeout` | integer | `30` | service | live, for new calls | Seconds to wait for any leg to answer before giving up, unless the call sets its own. Default: 30. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.insert_record_route` | boolean | `true` |  | never read: Record-Route is added to a response whenever it lacks one | Whether to insert Record-Route headers. |
| `b2bua.max_extension_digits` | integer | `6` | service | live, for new calls | The longest dialed string, in digits, taken as an extension; a longer all-digit string is normalized to E.164 as a phone number. Default: 6. |
| `b2bua.max_forwards` | integer | `70` |  | never read: requests always carry Max-Forwards: 70 | Max-Forwards for outbound requests (RFC 3261 §8.1.1.6). |

### `[b2bua.media_anchoring]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.media_anchoring.anchor_for_dtmf` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when DTMF must be heard, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_nat` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when NAT is detected, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_recording` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the call is recorded, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_transcoding` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the legs share no codec, in `Conditional` mode. |
| `b2bua.media_anchoring.mode` | one of Never, Always, Conditional | `Conditional` | service | live, for new calls | `Always` relays every call's media through this node (the SBC's default); `Never` never does, so its calls cannot be recorded here; `Conditional` (the plain default) decides per call. |
| `b2bua.media_anchoring.rewrite_sdp_connection` | boolean | `true` |  | never read: an anchored call's SDP is always rewritten | Rewrite SDP's c= line to the relay. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.relay_provisional_responses` | boolean | `true` |  | never read: provisional responses are always relayed | Whether to relay provisional (1xx) responses to the caller. |

### `[b2bua.session_timer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.session_timer.enabled` | boolean | `false` | service | live, for new calls | Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`) even when neither side asked for them, so a call whose far end vanished is ended. Off in the plain defaults; on in the SBC's. |
| `b2bua.session_timer.min_se_secs` | integer | `90` | service | live, for new calls | The shortest session interval accepted, in seconds (90 to 7200): a request asking for less is answered 422 with this as `Min-SE`. Default: 90. |
| `b2bua.session_timer.session_expires_secs` | integer | `1800` | service | live, for new calls | The session interval in seconds the node answers with when the caller asks for none or a longer one (90 to 86,400). Default: 1800. |

### `[b2bua.topology_hiding]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.topology_hiding.custom_user_agent` | string or none |  | service | live, for new calls | A Server header put in their place when `hide_user_agent` is on. Unset, none. |
| `b2bua.topology_hiding.hide_contact` | boolean | `false` | service | live, for new calls | Replace a relayed Contact with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_record_route` | boolean | `false` | service | live, for new calls | Replace relayed Record-Route headers with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_user_agent` | boolean | `false` | service | live, for new calls | Remove User-Agent and Server from relayed responses. |
| `b2bua.topology_hiding.hide_via` | boolean | `false` | service | live, for new calls | Keep only the top Via in relayed responses. |
| `b2bua.topology_hiding.local_domain` | string or none |  | service | live, for new calls | The domain the rewritten headers name, e.g. `sbc.example.com`. Unset, the node's own SIP address. |
| `b2bua.topology_hiding.mode` | one of None, Partial, Full | `None` | service | live, for new calls | How much is hidden: `None` (the plain default; nothing below applies), `Partial` or `Full` (the SBC's default). Either of the last two applies the switches below. |

### `[b2bua.transfer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.transfer.cleanup_on_failure` | boolean | `true` |  | never read: nothing in the code reads it | Clean up the original dialog when a transfer fails. |
| `b2bua.transfer.execute` | boolean | `true` | service | live, for new calls | The node carries out a phone's REFER itself (dials the target, moves the transferred party onto the new leg, parks it for a park code) instead of relaying it to the far phone (`docs/ENTERPRISE_CALLING.md` §3.2). On by default. |
| `b2bua.transfer.loop_detection` | boolean | `true` |  | never read: nothing in the code reads it | Detect transfer loops. |
| `b2bua.transfer.max_transfer_depth` | integer | `5` |  | never read: range-checked, but chained transfers are never counted | The deepest chain of transfers. |
| `b2bua.transfer.policy` | one of Allow, Deny, BlindOnly, AttendedOnly | `Allow` | service | live, for new calls | Which transfers are allowed: `Allow` (the default), `Deny`, `BlindOnly` or `AttendedOnly`. A REFER refused here is answered 403. |
| `b2bua.transfer.rate_limit_per_dialog` | integer | `3` | service | live, for new calls | REFERs one dialog may send within the node's rate window (one second unless set) before it is answered 429. Must be above zero unless `policy` is `Deny`. Default: 3 (5 at the SBC). |
| `b2bua.transfer.send_notify_progress` | boolean | `true` |  | never read: nothing in the code reads it | Send NOTIFY with the transfer's progress. |
| `b2bua.transfer.validate_refer_to` | boolean | `true` |  | never read: nothing in the code reads it | Check the Refer-To URI before forwarding. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.voicemail_server_uri` | string or none (uri) |  | platform | live | SIP URI of the voicemail server a call forwarded to voicemail is sent to, e.g. `sip:vm@voicemail.local`; only its host is used, with the mailbox as the user part. Unset, a call forwarded to voicemail cannot be placed. |

### `[cdr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr.dead_letter_days` | integer | `30` | service | restart (not yet live): the spool and its shipper are started with it | Days the spool keeps records nothing could store before removing them, since they may name people an erasure has to reach. Default: 30. |
| `cdr.fsync_interval_ms` | integer | `100` | service | restart (not yet live): the spool and its shipper are started with it | Milliseconds between syncs of the open spool segment to disk. Default: 100. |
| `cdr.segment_bytes` | integer | `16777216` | service | restart (not yet live): the spool and its shipper are started with it | Bytes a spool segment holds before a new one is started. Default: 16 MiB. |
| `cdr.ship_batch` | integer | `200` | service | restart (not yet live): the spool and its shipper are started with it | Records shipped per batch. Default: 200. |
| `cdr.sink` | one of local, stream | `local` | service | restart (not yet live): the shipper is started at startup | Where records ship: `local` (the default), the node's own database; `stream`, the Redis stream an `fcp-jobs` processor reads, which needs `spool_dir`. |
| `cdr.spool_dir` | string or none (path) |  | node | restart (not yet live): the spool is opened at startup | Where records are spooled before they ship. Unset, records go straight to the processor on a task each and are lost if it refuses them; set it on any node whose records matter. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `storage.redis_url`: the registry of rooms, placement, inter-node trunks and cross-node control. Off by default. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.migration_timeout_secs` | integer | `15` | service | restart (not yet live): membership and the cluster's control are made with it at startup | When this node drains, how long (seconds) the holder of a caller's leg has to move the caller to another node after the REFER before the caller is given up on and hung up with the rest (`docs/DISTRIBUTED_CONFERENCING.md`, phase 5). Default: 15. Migration needs `secret`. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |
| `cluster.secret` | string or none | secret | service | restart (not yet live): membership and the cluster's control are made with it at startup | Shared secret conference nodes present to one another for cross-node control (lock, kick, mute, gain, announce, end) over each other's `/internal` HTTP routes. The same value on every conference node. Without it a control request only reaches the node it was sent to. |
| `cluster.speaker_interval_ms` | integer | `400` | service | restart (not yet live): the cross-node speaker task takes it at startup | How often a node tells the peers hosting a room who is speaking on it, so every node runs the same active-speaker rule over the same candidates (`docs/DISTRIBUTED_CONFERENCING.md`). It has to be well inside the 800 ms a challenger needs to take the floor, or the nodes would decide on stale levels. 0 turns cross-node speaker agreement off: each node then picks from its own callers and a peer's tile never wins. |
| `cluster.trunk_reconcile_interval_secs` | integer | `2` | service | restart (not yet live): the inter-node trunk tasks take it at startup | How often inter-node conference trunks are reconciled against the conference registry, in seconds (default: 2). Trunks are also reconciled immediately on every local join and leave; this bounds how long a peer that started hosting a room waits to be trunked. |
| `cluster.trunk_rtp_timeout_secs` | integer | `30` | service | restart (not yet live): the inter-node trunk tasks take it at startup | An inter-node trunk that has received no RTP for this long (seconds) is presumed dead — its peer crashed, restarted, or lost the session — and is torn down so the reconciler dials it again. Trunks send a frame every 20 ms even when silent, so this measures liveness, not speech. Default: 30. `0` disables the check. |
| `cluster.trunk_srtp` | boolean | `true` | service | restart (not yet live): the inter-node trunk tasks take it at startup | Encrypt inter-node trunk media with SDES-SRTP (AES_CM_128_HMAC_SHA1_80), keyed over the mutual-TLS signaling. Default: true. A dialing node that offers SRTP refuses an answer without it, so set the same value on every conference node. |

### `[conference]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.allowed_codecs` | list of string or none |  | service | live | The audio codecs participants may use (`PCMU`, `PCMA`, `G722`, `G729`, `OPUS`, `L16`); unset, all the node supports. |
| `conference.announcements_dir` | string (path) | `/var/fcp/conference/announcements` | node | restart (directory): it is made at startup and the beacon measures it | Where announcement WAV files are kept: relative sound paths are found here. Made at startup if missing. |
| `conference.auto_destroy_empty_rooms` | boolean | `true` | service | live | End a room when its last participant leaves, unless its meeting is permanent. On by default. |
| `conference.bfcp_bind` | string or none (address) |  | node | restart (not yet live): the socket is bound at startup | Where BFCP (RFC 8855) floor control for SIP room systems listens, UDP and TCP on the same address (design §15.6, 7e): a caller whose offer carries `m=application … UDP/BFCP` or `TCP/BFCP` beside an `a=content:slides` section is answered as its floor control server here. Unset, such sections are rejected and the floor is implicit. |
| `conference.cache_ttl_secs` | integer | `5` | service | live | Seconds a meeting looked up is kept in memory; 0 looks it up each time. Default: 5. |
| `conference.content_idle_secs` | integer | `30` | service | live | Seconds a presenter may send nothing before the shared screen's floor is given up (design §15.6). Judged on packets, not frames: a slide that has not changed is still being shared. Default: 30. |
| `conference.default_max_participants` | integer | `0` |  | never read: a room's limit is its meeting's `max_participants` | Default participant limit for new rooms. |
| `conference.dial_out_timeout_secs` | integer | `30` | service | live | Seconds a dial-out from a room may ring before it is given up. Default: 30. |
| `conference.dtmf_enabled` | boolean | `true` | service | live | Let participants control the room by keypad (`*6` mute, `*7` louder and the rest). On by default. |
| `conference.enable_srtp` | boolean | `false` | service | live | Answer SDES-SRTP (`a=crypto`) for callers that offer it. Off by default. |
| `conference.enable_vad` | boolean | `true` |  | never read: nothing reads it | Voice activity detection. |
| `conference.exit_sound` | string or none |  | service | live | The WAV file played when someone leaves, when a meeting names none of its own. Unset, a built-in tone. |
| `conference.frame_size` | integer | `160` | service | restart (not yet live): the conference bridge is built at startup | Samples in a mixer frame: 20 ms at `sample_rate` (160 at 8 kHz). Another value is warned of. |

### `[conference.hls]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.hls.dir` | string or none (path) |  | node | live | Where each sitting's stream is written, in a directory named for the sitting. Default: `hls` under `recordings_dir`. |
| `conference.hls.enabled` | boolean | `false` | service | live | Whether this node streams at all. A build without the `recording-mp4` feature cannot, and says so at startup. Default: false. |
| `conference.hls.public_url` | string or none (url) |  | platform | live | The base URL players reach the bucket's objects by, a CDN in front of it: a segment is sent to `<public_url>/<key>`. Unset, the bucket's own URL. |

### `[conference.hls.s3]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.hls.s3.access_key_id` | string or none | secret | platform | live | The access key. Unset, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN` from the environment. |
| `conference.hls.s3.bucket` | string |  | platform | live | The bucket. |
| `conference.hls.s3.endpoint` | string or none (url) |  | platform | live | The store's base URL; AWS's regional endpoint when unset. |
| `conference.hls.s3.path_style` | boolean | `false` | platform | live | Address the bucket in the path rather than the host name; most self-hosted stores want this. |
| `conference.hls.s3.prefix` | string or none |  | platform | live | What every key starts with: `firmware/` for images, `captures/` for captures, `hls/` for a webinar's streams, unless set. |
| `conference.hls.s3.region` | string | `us-east-1` | platform | live | The bucket's region, signed into each request. |
| `conference.hls.s3.secret_access_key` | string or none | secret | platform | live | The secret of `access_key_id`. |
| `conference.hls.s3.session_token` | string or none | secret | platform | live | A session token for temporary credentials. |

### `[conference.hls]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.hls.segment_secs` | integer | `2` | service | live | Each segment's target length in seconds; a segment ends at the first keyframe past it. Default: 2. |

### `[conference]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.invalid_pin_sound` | string or none |  | service | live | The WAV file played after a wrong PIN, when a meeting names none of its own. |
| `conference.jitter_buffer_ms` | integer | `40` | service | live | Each participant's jitter buffer, in milliseconds. Default: 40. |
| `conference.join_secret` | string or none | secret | platform | live | The secret join tokens are signed with — the same value as the admin API's `[conference] join_secret`. An INVITE carrying an `X-FCP-Join` header is admitted on the token's say-so (tenant, room, name, role) with no PIN; without this set, such an INVITE is refused. A secret: never stored with the section, each node keeps it from its own file and environment (`fcp_core::load_section`). |
| `conference.join_sound` | string or none |  | service | live | The WAV file played when someone joins, when a meeting names none of its own. Unset, a built-in tone. |
| `conference.lobby_admit_per_sec` | integer | `50` | service | live | How many attendees waiting in a webinar's lobby are let in each second once it goes live (`docs/WEBINARS.md` §2.6), so a thousand do not join the mixer in one frame. Default: 50. |
| `conference.lobby_max_wait_secs` | integer | `7200` | service | live | The longest an attendee waits in a webinar's lobby before being let go, in seconds. Default: 7200. Set 0 for unlimited. |
| `conference.max_announcement_size_mb` | integer | `10` | service | live | The largest announcement file a room will play, in megabytes; 0, no limit. Default: 10. |
| `conference.max_invite_rate_per_ip` | integer | `10` | service | live | INVITEs a second one source address may send, against PIN guessing and floods; 0, no limit. Default: 10. |
| `conference.max_participants_per_node` | integer | `500` | node | live | Participants across every room on this node, so many large rooms cannot exhaust its memory; 0, no limit (not recommended). Default: 500. |
| `conference.max_pin_attempts` | integer | `3` | service | live | Wrong PINs before the caller is hung up. Default: 3. |
| `conference.max_recording_size_mb` | integer | `500` | service | restart (not yet live): the size check is started, or not, at startup | The largest recording, in megabytes: a recording reaching it is stopped. 0, no limit. Default: 500. |
| `conference.max_wait_for_moderator_secs` | integer | `300` | service | live | Seconds a participant waits for a moderator before being hung up. Default: 300; 0 waits for ever. |
| `conference.meeting_cache_max_size` | integer | `10000` | service | live | Meetings kept in memory at most. Default: 10000. |
| `conference.min_session_expires_secs` | integer | `90` | service | live | The shortest session timer (RFC 4028 Min-SE) a caller may ask for, in seconds. Default: 90. |
| `conference.moh_announcement_interval_secs` | integer | `30` | service | live | Seconds between repeats of the wait-for-moderator announcement: it plays once, then hold music (or silence) for this long, then again. Default: 30. |
| `conference.moh_sound` | string or none |  | service | live | The WAV file played as hold music while participants wait for a moderator, when a meeting names none of its own. |
| `conference.pin_prompt_sound` | string or none |  | service | live | The WAV file that asks for the PIN, when a meeting names none of its own. A relative path is found in `announcements_dir`. |
| `conference.pin_timeout_secs` | integer | `10` | service | live | Seconds a caller has to enter a PIN. Default: 10. |
| `conference.recording_audio_bitrate` | integer | `64000` | service | live | Opus bitrate for a recording's audio, in bits per second (6000 to 510000). Default: 64000. |
| `conference.recording_cleanup_interval_secs` | integer | `3600` | service | restart (not yet live): the recording cleanup task takes it at startup | Seconds between retention sweeps of recordings. Default: 3600. |
| `conference.recording_format` | string | `auto` | service | live | What to record a room to: `wav` (mixed audio only, as recordings have always been), `webm` (VP8 or VP9 with Opus), `mp4` (H.264, HEVC or AV1 with Opus, fragmented — the container every player opens, and what a GPU node records on its encoder) or `auto` (design §15.9): MP4 when the meeting has video and this node can encode H.264 — natively or on its device — WebM when it can encode VP8 or VP9 instead, WAV otherwise. A build without the `recording-webm` / `recording-mp4` feature records what it can, and logs that at startup. |
| `conference.recording_resolution` | string or none |  | service | live | The size a recording's video is written at, e.g. `720p` or `640x360`. The room's own is the default and the cap. |
| `conference.recording_retention_days` | integer or none |  | service | restart (not yet live): the recording cleanup task takes it at startup | Days a recording is kept when its tenant has no retention policy of its own; the tenant's policy wins. Unset or 0, kept for ever. Also how old a file no row knows must be before the sweep deletes it. |
| `conference.recording_size_check_interval_secs` | integer | `30` | service | restart (not yet live): the recording size monitor takes it at startup | Seconds between checks of recordings against `max_recording_size_mb`. Default: 30. |
| `conference.recording_video_codec` | string | `auto` | service | live | The codec a recording's video track uses: `auto` (the container's first codec this node encodes — H.264 for MP4, VP8 for WebM), `h264`, `hevc`, `av1` (MP4) or `vp8`, `vp9` (WebM). With `recording_format = auto` a named codec also picks its container. Ignored when the node cannot encode it. |
| `conference.recordings_dir` | string (path) | `/var/fcp/conference/recordings` | node | restart (directory): the recording cleanup and the beacon's disk measure take it at startup | Where rooms are recorded, and streams written unless `hls.dir` says otherwise. Made at startup if missing. |

### `[conference.rtmp]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.rtmp.audio_bitrate` | integer | `128000` | service | live | AAC's bit rate, bits a second. Default: 128 000. |
| `conference.rtmp.enabled` | boolean | `false` | service | live | Whether this node pushes at all: a webinar whose meeting has an RTMP destination is pushed from its stage while live. A build without the `rtmp` feature cannot, and says so at startup. Default: false. |
| `conference.rtmp.keyframe_secs` | integer | `2` | service | live | How often a keyframe is asked for, in seconds: services want one every 2 to 4. Default: 2. |

### `[conference]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.sample_rate` | integer | `8000` | service | restart (not yet live): the conference bridge is built at startup | The mixer's sample rate in hertz: 8000, 16000, 32000 or 48000. Default: 8000. |
| `conference.session_expires_secs` | integer | `1800` | service | restart (not yet live): the session reaper is started, or not, at startup | The session timer (RFC 4028) in seconds: a session not refreshed within it is taken to be dead and ended. 0 turns session timers off. Default: 1800. |
| `conference.video_benchmark_seconds` | integer | `10` | node | restart (device): the benchmark runs once, at startup | Seconds the video self-benchmark may take at start, pricing each usable codec on this node's codec pool before the first cluster heartbeat (design §9.3). `0` skips it and uses the phase 0 table. Default: 10. |
| `conference.video_budget_headroom` | number | `0.8` | node | restart (not yet live): the video budget is worked out at startup | Share of the codec pool's time the video budget may commit (0.05–1.0); the rest absorbs content harder than the benchmark's and the async side's work. Default: 0.8. |
| `conference.video_codec_threads` | integer or none | `two fewer than the machine's cores, at least one` | node | restart (device): the codec pool is made at startup | Threads in the video codec pool (decode, compose and encode never run on the async runtime). Unset, two fewer than the machine's cores, at least one. |
| `conference.video_device` | string | `host` | node | restart (device): the device is opened at startup | Where this node's video rooms run (design §15.7): `host`, or a GPU as `backend:address` — `cuda:0` for the first NVIDIA device. A GPU needs the `video-hwaccel` build feature and the FFmpeg it was built against; a device that does not open at start leaves the node on the host with a warning. A room on a device decodes, composes and encodes there, and runs on the host any stage the device lacks (VP8 and VP9 encoding on NVIDIA). Default: `host`. |
| `conference.video_egress_mbps` | integer | `1000` | node | restart (not yet live): the video budget is worked out at startup | The node's link in megabits a second (FORWARDING_ROOMS §3): what every composite and forwarded stream it sends shares. A join is admitted only where its egress fits beside its codec time, and placement weighs what is left. Set it to the link's speed. Default: 1000. |
| `conference.video_native_codecs_only` | boolean | `true` | service | restart (not yet live): the node's video codecs are chosen and priced at startup | Offer callers only video codecs with a native binding compiled in (`video-vpx`, `video-openh264`, `video-dav1d` + `video-svt-av1`). Off, the raw test codec answers for every codec — for loopback tests only, never for a real phone. Default: on. |
| `conference.webinar_stage_grace_secs` | integer | `120` | service | live | How long a live webinar's stage may be empty (no host, panelist or promoted attendee) before the webinar ends, in seconds: a host whose call drops has this long to call back. Default: 120. |

### `[events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `events.auth_token` | string or none | secret | platform | live | Bearer token for the events server's ingest endpoint. |
| `events.circuit_breaker_cooldown_secs` | integer | `30` | service | live | Seconds the node stops posting after too many failures, before it tries once. Default: 30. |
| `events.circuit_breaker_threshold` | integer | `5` | service | live | Failures in a row after which the node stops posting for `circuit_breaker_cooldown_secs`. Default: 5. |
| `events.max_concurrent` | integer | `50` | service | live | Posts in flight at once. Default: 50. |
| `events.max_retries` | integer | `3` | service | live | Attempts after the first for an event the events server did not take. Default: 3. |
| `events.server_url` | string or none (url) |  | platform | live | The events server's ingest endpoint (`http://fcp-events-server:8081/ingest`) this node posts its events to. Unset, its events go nowhere. |
| `events.timeout_secs` | integer | `5` | service | live | Seconds a post to the events server may take. Default: 5. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.advertised_address` | string or none (address) |  | node | restart (not yet live): membership is joined at startup with it | Address peer nodes reach this HTTP API on, advertised in cluster membership for cross-node conference control. Defaults to `bind_address`, with an unspecified IP (`0.0.0.0`) replaced by `sip.local_ip`. |
| `http.auth_enabled` | boolean | `false` | service | live | Require `auth_token` on the protected routes. Required on a non-loopback bind. |
| `http.auth_token` | string or none | secret | service | live | Bearer token for the HTTP API, with `auth_enabled`. |
| `http.bind_address` | string (address) | `127.0.0.1:8090` | node | restart (not yet live): the socket is bound at startup | Where the HTTP API listens. Loopback by default (`127.0.0.1:8090`); a non-loopback bind needs `auth_enabled` and `auth_token`. |
| `http.max_body_size_kb` | integer | `64` | service | restart (not yet live): the body limit is made with the HTTP routes at startup | The largest request body, in kilobytes. Default: 64. |
| `http.rate_limit_rps` | integer or none |  | service | restart (not yet live): the rate limiter is made with the HTTP routes at startup | Requests a second one source address may make of the protected routes; unset or 0, no limit. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[media]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `media.codecs` | list of string | `["PCMU","PCMA"]` |  | never read: the codecs offered are the media engine's, answered from each leg's SDP | Codecs to offer. |
| `media.public_ip` | string or none |  | node | restart (socket): the conference handler and the media addresses are made with it at startup | The address put in SDP for this node's RTP, needed behind NAT or in a container. Unset, `sip.local_ip` or the detected address. |
| `media.rtp_port_end` | integer | `20000` | node | restart (not yet live): the RTP port range is allocated at startup | The last UDP port of this node's RTP range. |
| `media.rtp_port_start` | integer | `10000` | node | restart (not yet live): the RTP port range is allocated at startup | The first UDP port of this node's RTP range. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.config_reload_interval_secs` | integer | `10` |  | never read: the node takes every change from the settings store as the admin makes it (C7); there is no file watcher | Seconds between looks at the file and the stored sections for a change, which reloaded `[conference]` and `[ai]` live before C7. |
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | restart (not yet live): the SIP handler, the conference handler and the HTTP API are made with it at startup | The tenant a room and its meeting are in when nothing names one: the nil tenant unless set. |
| `service.drain_wait_secs` | integer | `0` | service | live | On shutdown, how long (seconds) to keep serving the callers already here — refusing new ones and, in a cluster, advertised as draining so placement sends new participants elsewhere — before hanging up whoever is still connected. Default: 0 (hang up at once, as before). |
| `service.node_id` | string | `conference-<random UUID>` |  | bootstrap | This node's id: its row on the Services page and its layer in the store. |
| `service.service_type` | string | `conference` |  | bootstrap | The kind of service this node is in cluster membership, `conference`: leave it unset. |
| `service.shutdown_timeout_secs` | integer | `30` | service | live | Seconds a stop waits for the rooms' sessions to close before it forces them. Default: 30; 0 waits for ever (not recommended). |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.local_ip` | string or none |  | node | restart (socket): the transports, the UAC, the SIP handler and the local URI are made with it at startup | The address this node puts in its Contact and SDP, and advertises in cluster membership in place of an unspecified bind. Unset, it is detected from the host's interfaces. |
| `sip.local_uri` | string or none |  | node | restart (socket): the UAC, the SIP handler and the conference handler are made with it at startup | This node's own SIP URI, its From and Contact. Unset, `sip:conference@<local_ip>`, with the port when it is not 5060. |
| `sip.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport's limiter is set once, before the first packet | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.tcp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over TCP: where it listens. |
| `sip.tls_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP-over-TLS listener bind address (e.g. `0.0.0.0:5061`). Needs `tls_cert_path` / `tls_key_path`. Inter-node conference trunks arrive here and nowhere else. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure listeners' TLS certificate (PEM). |
| `sip.tls_client_auth` | string | `required` | service | restart (not yet live): the TLS listeners' client-certificate check is built at startup | With `tls_client_ca_path`: `required` (default) refuses a TLS peer without a client certificate at the handshake; `optional` admits it with no identity, which a trunk INVITE is then rejected for. |
| `sip.tls_client_ca_path` | string or none (path) |  | node | restart (not yet live): the TLS listeners' client-certificate check is built at startup | PEM bundle of the CA(s) that (a) client certificates presented on the TLS and WSS listeners must chain to and (b) the certificates of peer nodes this node dials over TLS are accepted under. This is the cluster CA; it is what authenticates a trunk INVITE. |
| `sip.tls_client_cert_path` | string or none (path) |  | node | restart (not yet live): this node's outbound TLS identity is loaded at startup | Certificate this node presents on outbound TLS (its identity to peers). Defaults to `tls_cert_path` / `tls_key_path`. |
| `sip.tls_client_key_path` | string or none (path) |  | node | restart (not yet live): this node's outbound TLS identity is loaded at startup | The private key of `tls_client_cert_path`. |
| `sip.tls_key_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure listeners' TLS private key (PEM). |
| `sip.trusted_edges` | list of string | `[]` | service | live | The peers whose `X-FCP-*` claims about a call this node believes, as addresses or CIDR ranges (`docs/EDGE_SECURITY.md` §2.3): the WebRTC gateway and the call manager, which name the record a leg belongs to in `X-FCP-Call-Id`. From any other peer those headers are taken away before anything reads them, since a caller who chooses the id chooses whose call their leg is billed against. Empty believes nobody. Inter-node trunks are not listed here: they prove themselves with a client certificate. |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over UDP: where it listens. |
| `sip.ws_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. Needs `tls_cert_path` and `tls_key_path`. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica is set up with it when the pool is made | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis cluster membership heartbeats into, and the node's service beacon (`docs/SERVICES.md`) is written to. Unset, the node is neither a member nor listed. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `trunks` | records | `[]` |  | content: the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a) | Platform trunks kept in the file, for dial-outs from a room. |

### `[tts]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `tts.api_key` | string or none | secret | service | restart (not yet live): the speech service is made with it at startup | The API key of `openai` or `google_cloud`. |
| `tts.cache_dir` | string (path) | `/var/fcp/conference/tts_cache` | node | restart (directory): the speech service is made with it at startup, and the generated tones are written there | Where synthesized prompts and tones are cached on this node. |
| `tts.cache_max_size_mb` | integer | `100` | node | restart (not yet live): the speech service is made with it at startup | The most the cache may hold, in megabytes. Default: 100. |
| `tts.enabled` | boolean | `false` | service | restart (not yet live): the speech service is made, or not, at startup | Synthesize prompts. Off by default: meetings' spoken prompts are then silent unless their files exist. |
| `tts.engine` | string | `kokoro` | service | restart (not yet live): the speech service is made with it at startup | The local engine, with `provider = "local"`. Default: `kokoro`. |
| `tts.language` | string | `en-US` | service | restart (not yet live): the speech service is made with it at startup | The language (BCP 47) prompts are spoken in when a meeting names none. Default: `en-US`. |
| `tts.provider` | string | `local` | service | restart (not yet live): the speech service is made with it at startup | Who speaks: `local` or `kokoro` (a Kokoro process on this node), `openai` or `google_cloud` (with `api_key`). Default: `local`. |
| `tts.python_path` | string or none (path) |  | node | restart (not yet live): the speech service is made with it at startup | The Python interpreter Kokoro runs under (e.g. `.venv/bin/python3`), with `provider = "local"`. |
| `tts.voice` | string or none |  | service | restart (not yet live): the speech service is made with it at startup | The voice prompts are spoken in; unset, the provider's default. |

## ivr


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live, for new calls | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live, for new calls | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live, for new calls | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live, for new calls | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live, for new calls | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live, for new calls | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live, for new calls | Seconds to put in `Retry-After` when refusing. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.cloud_edge_uri` | string or none (uri) |  | platform | live | The cloud's edge (its SBC) as a SIP URI, at a call manager of the cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a hybrid site serves is sent there. Unset, such a call is rung here, where nothing answers it. |
| `b2bua.conference_migration` | boolean | `true` | service | live, for new calls | When a conference node drains, carry out the REFER it sends on a conference call: a new leg to the node it names, the caller re-INVITEd, the old leg dropped. Off, the REFER is refused 603 and the caller is hung up when the node finishes draining. On by default. |
| `b2bua.conference_node_capacity` | integer | `0` | service | live, for new calls | Participants one conference node hosts for a room before new joiners are placed on another node (cascaded mixing); read by the call manager with cluster membership. `0`, the default, keeps every room on one node. |
| `b2bua.conference_server_uri` | string or none (uri) |  | platform | live | SIP URI of the conference server a call to a meeting's room number is sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is reached only through cluster placement. |
| `b2bua.conference_webinar_stage_share` | integer | `50` | service | live, for new calls | Percent of `conference_node_capacity` a webinar's stage node takes of its attendees before the rest go to edge nodes (`docs/WEBINARS.md` §2.7). Default: 50. |

### `[b2bua.forking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.forking.deduplicate_provisionals` | boolean | `true` | service | live, for new calls | Relay one of each provisional response (such as 180 Ringing) from forked legs, not one per leg. On by default. |
| `b2bua.forking.early_media_policy` | one of FirstOnly, None | `FirstOnly` | service | live, for new calls | Early media from forked legs: `FirstOnly` (the default) relays the first leg's; `None` relays none. |
| `b2bua.forking.max_parallel_legs` | integer | `10` | service | live, for new calls | The most legs one call rings at once. Default: 10. |
| `b2bua.forking.mode` | one of Single, Parallel, Sequential | `Single` |  | never read: ring groups and hunt groups choose their own forking | Forking mode: `Single`, `Parallel` or `Sequential`. |
| `b2bua.forking.propagate_cancel` | boolean | `true` |  | never read: the other legs are always cancelled | CANCEL the other legs when one answers. |
| `b2bua.forking.timeout` | integer | `30` | service | live, for new calls | Seconds to wait for any leg to answer before giving up, unless the call sets its own. Default: 30. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.insert_record_route` | boolean | `true` |  | never read: Record-Route is added to a response whenever it lacks one | Whether to insert Record-Route headers. |
| `b2bua.max_extension_digits` | integer | `6` | service | live, for new calls | The longest dialed string, in digits, taken as an extension; a longer all-digit string is normalized to E.164 as a phone number. Default: 6. |
| `b2bua.max_forwards` | integer | `70` |  | never read: requests always carry Max-Forwards: 70 | Max-Forwards for outbound requests (RFC 3261 §8.1.1.6). |

### `[b2bua.media_anchoring]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.media_anchoring.anchor_for_dtmf` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when DTMF must be heard, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_nat` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when NAT is detected, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_recording` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the call is recorded, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_transcoding` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the legs share no codec, in `Conditional` mode. |
| `b2bua.media_anchoring.mode` | one of Never, Always, Conditional | `Conditional` | service | live, for new calls | `Always` relays every call's media through this node (the SBC's default); `Never` never does, so its calls cannot be recorded here; `Conditional` (the plain default) decides per call. |
| `b2bua.media_anchoring.rewrite_sdp_connection` | boolean | `true` |  | never read: an anchored call's SDP is always rewritten | Rewrite SDP's c= line to the relay. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.relay_provisional_responses` | boolean | `true` |  | never read: provisional responses are always relayed | Whether to relay provisional (1xx) responses to the caller. |

### `[b2bua.session_timer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.session_timer.enabled` | boolean | `false` | service | live, for new calls | Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`) even when neither side asked for them, so a call whose far end vanished is ended. Off in the plain defaults; on in the SBC's. |
| `b2bua.session_timer.min_se_secs` | integer | `90` | service | live, for new calls | The shortest session interval accepted, in seconds (90 to 7200): a request asking for less is answered 422 with this as `Min-SE`. Default: 90. |
| `b2bua.session_timer.session_expires_secs` | integer | `1800` | service | live, for new calls | The session interval in seconds the node answers with when the caller asks for none or a longer one (90 to 86,400). Default: 1800. |

### `[b2bua.topology_hiding]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.topology_hiding.custom_user_agent` | string or none |  | service | live, for new calls | A Server header put in their place when `hide_user_agent` is on. Unset, none. |
| `b2bua.topology_hiding.hide_contact` | boolean | `false` | service | live, for new calls | Replace a relayed Contact with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_record_route` | boolean | `false` | service | live, for new calls | Replace relayed Record-Route headers with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_user_agent` | boolean | `false` | service | live, for new calls | Remove User-Agent and Server from relayed responses. |
| `b2bua.topology_hiding.hide_via` | boolean | `false` | service | live, for new calls | Keep only the top Via in relayed responses. |
| `b2bua.topology_hiding.local_domain` | string or none |  | service | live, for new calls | The domain the rewritten headers name, e.g. `sbc.example.com`. Unset, the node's own SIP address. |
| `b2bua.topology_hiding.mode` | one of None, Partial, Full | `None` | service | live, for new calls | How much is hidden: `None` (the plain default; nothing below applies), `Partial` or `Full` (the SBC's default). Either of the last two applies the switches below. |

### `[b2bua.transfer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.transfer.cleanup_on_failure` | boolean | `true` |  | never read: nothing in the code reads it | Clean up the original dialog when a transfer fails. |
| `b2bua.transfer.execute` | boolean | `true` | service | live, for new calls | The node carries out a phone's REFER itself (dials the target, moves the transferred party onto the new leg, parks it for a park code) instead of relaying it to the far phone (`docs/ENTERPRISE_CALLING.md` §3.2). On by default. |
| `b2bua.transfer.loop_detection` | boolean | `true` |  | never read: nothing in the code reads it | Detect transfer loops. |
| `b2bua.transfer.max_transfer_depth` | integer | `5` |  | never read: range-checked, but chained transfers are never counted | The deepest chain of transfers. |
| `b2bua.transfer.policy` | one of Allow, Deny, BlindOnly, AttendedOnly | `Allow` | service | live, for new calls | Which transfers are allowed: `Allow` (the default), `Deny`, `BlindOnly` or `AttendedOnly`. A REFER refused here is answered 403. |
| `b2bua.transfer.rate_limit_per_dialog` | integer | `3` | service | live, for new calls | REFERs one dialog may send within the node's rate window (one second unless set) before it is answered 429. Must be above zero unless `policy` is `Deny`. Default: 3 (5 at the SBC). |
| `b2bua.transfer.send_notify_progress` | boolean | `true` |  | never read: nothing in the code reads it | Send NOTIFY with the transfer's progress. |
| `b2bua.transfer.validate_refer_to` | boolean | `true` |  | never read: nothing in the code reads it | Check the Refer-To URI before forwarding. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.voicemail_server_uri` | string or none (uri) |  | platform | live | SIP URI of the voicemail server a call forwarded to voicemail is sent to, e.g. `sip:vm@voicemail.local`; only its host is used, with the mailbox as the user part. Unset, a call forwarded to voicemail cannot be placed. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `storage.redis_url`, so placement, drain and the admin see this node. Off by default. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `events.auth_token` | string or none | secret | platform | live | Bearer token for the events server's ingest endpoint. |
| `events.server_url` | string or none (url) |  | platform | live | The events server's ingest endpoint (`http://fcp-events-server:8081/ingest`) this node posts its events to. Unset, its events go nowhere. |

### `[flows]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `flows.audio_path` | string or none |  |  | never read: the media manager is never given it | Search path for a Play node's audio files. |
| `flows.default_flow_id` | string or none |  | service | live | The flow a call runs when no route matches its number. Unset, the first enabled flow in the database of `service.default_tenant_id`. |
| `flows.routes` | records | `[]` |  | content: numbers' destinations, which phone numbers already have (§2.9, C9) | Numbers and the flow each runs: `[[flows.routes]]` with `did` and `flow_id`. |
| `flows.tts_api_key` | string or none |  |  | never read: the IVR speaks through `remote` or a local engine; neither takes a key here | A cloud speech provider's API key. |
| `flows.tts_language` | string | `en-US` | service | restart (not yet live): the media manager's speech service is made with it at startup | The language (BCP 47) flows speak in when a node names none. Default: `en-US`. |
| `flows.tts_provider` | string | `none` | service | restart (not yet live): the speech service is made, or not, at startup | How flows speak text: `remote` (the shared `fcp-tts-server` at `tts_remote_url`), `local` or `kokoro` (a Kokoro process on this node), or `none` (the default: Say and Gather prompts are silent). |
| `flows.tts_remote_token` | string or none | secret | platform | restart (not yet live): the media manager's speech service is made with it at startup | Bearer token for the shared `fcp-tts-server` (one of its `[auth] tokens`). |
| `flows.tts_remote_url` | string or none (url) |  | platform | restart (not yet live): the media manager's speech service is made with it at startup | The shared `fcp-tts-server`, with `tts_provider = "remote"`. Unset, `http://localhost:8093`. |
| `flows.tts_voice` | string or none |  | service | restart (not yet live): the media manager's speech service is made with it at startup | The voice flows speak in when a node names none; unset, the provider's default. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.api_token` | string or none | secret | service | live | Bearer token for the HTTP API. A public bind requires it. |
| `http.bind_address` | string (address) | `127.0.0.1:8086` | node | restart (not yet live): the socket is bound at startup | Where the HTTP API (health, status, flows, drain) listens. Loopback by default (`127.0.0.1:8086`); a non-loopback bind needs `api_token`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[media]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `media.codecs` | list of string | `["PCMU","PCMA"]` |  | never read: the codecs offered are the media engine's, answered from each leg's SDP | Codecs to offer. |
| `media.public_ip` | string or none |  | node | restart (socket): the SIP handler, the flow handler and the media manager are made with it at startup | The address put in SDP for this node's RTP, needed behind NAT or in a container. Unset, `sip.local_ip` or the detected address. |
| `media.rtp_port_end` | integer | `20000` | node | restart (not yet live): the RTP port range is allocated at startup | The last UDP port of this node's RTP range. |
| `media.rtp_port_start` | integer | `10000` | node | restart (not yet live): the RTP port range is allocated at startup | The first UDP port of this node's RTP range. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | restart (not yet live): the SIP handler and the default flow's discovery are made with it at startup | The tenant a call and its flows are in when nothing names one: the nil tenant unless set. |
| `service.drain_wait_secs` | integer | `0` | service | live | Seconds a drain waits for the callers in a flow to finish before the node ends what is left (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). Zero — the default — is what this binary always did: it stops where it stands. |
| `service.node_id` | string | `ivr-<random UUID>` |  | bootstrap | This node's id: its row on the Services page and its layer in the store. |
| `service.service_type` | string | `ivr` |  | bootstrap | The kind of service this node is in cluster membership, `ivr`: leave it unset. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.local_ip` | string or none |  | node | restart (socket): the transports, the UAC, the SIP handler and the local URI are made with it at startup | The address this node puts in its Contact and SDP. Unset, it is detected from the host's interfaces. |
| `sip.local_uri` | string or none |  | node | restart (socket): the UAC, the SIP handler and the flow handler are made with it at startup | This node's own SIP URI, its From and Contact. Unset, `sip:ivr@<local_ip>`, with the port when it is not 5060. |
| `sip.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport's limiter is set once, before the first packet | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.tcp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over TCP: where it listens. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure listeners' TLS certificate (PEM). |
| `sip.tls_key_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure listeners' TLS private key (PEM). |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over UDP: where it listens. |
| `sip.ws_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. Needs `tls_cert_path` and `tls_key_path`. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica is set up with it when the pool is made | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis cluster membership heartbeats into, and the node's service beacon (`docs/SERVICES.md`) is written to. Unset, the node is neither a member nor listed. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `trunks` | records | `[]` |  | content: the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a) | Platform trunks kept in the file, for a flow's Dial node to call out through. |

## voicemail


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live, for new calls | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live, for new calls | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live, for new calls | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live, for new calls | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live, for new calls | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live, for new calls | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live, for new calls | Seconds to put in `Retry-After` when refusing. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.cloud_edge_uri` | string or none (uri) |  | platform | live | The cloud's edge (its SBC) as a SIP URI, at a call manager of the cloud's (`docs/LOCATION_DIAL_PLANS.md` L4): a number or extension a hybrid site serves is sent there. Unset, such a call is rung here, where nothing answers it. |
| `b2bua.conference_migration` | boolean | `true` | service | live, for new calls | When a conference node drains, carry out the REFER it sends on a conference call: a new leg to the node it names, the caller re-INVITEd, the old leg dropped. Off, the REFER is refused 603 and the caller is hung up when the node finishes draining. On by default. |
| `b2bua.conference_node_capacity` | integer | `0` | service | live, for new calls | Participants one conference node hosts for a room before new joiners are placed on another node (cascaded mixing); read by the call manager with cluster membership. `0`, the default, keeps every room on one node. |
| `b2bua.conference_server_uri` | string or none (uri) |  | platform | live | SIP URI of the conference server a call to a meeting's room number is sent to, e.g. `sip:conference@conference.local:5074`. Unset, a room is reached only through cluster placement. |
| `b2bua.conference_webinar_stage_share` | integer | `50` | service | live, for new calls | Percent of `conference_node_capacity` a webinar's stage node takes of its attendees before the rest go to edge nodes (`docs/WEBINARS.md` §2.7). Default: 50. |

### `[b2bua.forking]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.forking.deduplicate_provisionals` | boolean | `true` | service | live, for new calls | Relay one of each provisional response (such as 180 Ringing) from forked legs, not one per leg. On by default. |
| `b2bua.forking.early_media_policy` | one of FirstOnly, None | `FirstOnly` | service | live, for new calls | Early media from forked legs: `FirstOnly` (the default) relays the first leg's; `None` relays none. |
| `b2bua.forking.max_parallel_legs` | integer | `10` | service | live, for new calls | The most legs one call rings at once. Default: 10. |
| `b2bua.forking.mode` | one of Single, Parallel, Sequential | `Single` |  | never read: ring groups and hunt groups choose their own forking | Forking mode: `Single`, `Parallel` or `Sequential`. |
| `b2bua.forking.propagate_cancel` | boolean | `true` |  | never read: the other legs are always cancelled | CANCEL the other legs when one answers. |
| `b2bua.forking.timeout` | integer | `30` | service | live, for new calls | Seconds to wait for any leg to answer before giving up, unless the call sets its own. Default: 30. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.insert_record_route` | boolean | `true` |  | never read: Record-Route is added to a response whenever it lacks one | Whether to insert Record-Route headers. |
| `b2bua.max_extension_digits` | integer | `6` | service | live, for new calls | The longest dialed string, in digits, taken as an extension; a longer all-digit string is normalized to E.164 as a phone number. Default: 6. |
| `b2bua.max_forwards` | integer | `70` |  | never read: requests always carry Max-Forwards: 70 | Max-Forwards for outbound requests (RFC 3261 §8.1.1.6). |

### `[b2bua.media_anchoring]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.media_anchoring.anchor_for_dtmf` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when DTMF must be heard, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_nat` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when NAT is detected, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_recording` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the call is recorded, in `Conditional` mode. |
| `b2bua.media_anchoring.anchor_for_transcoding` | boolean | `true` |  | never read: the per-call decision does not read these flags | Anchor when the legs share no codec, in `Conditional` mode. |
| `b2bua.media_anchoring.mode` | one of Never, Always, Conditional | `Conditional` | service | live, for new calls | `Always` relays every call's media through this node (the SBC's default); `Never` never does, so its calls cannot be recorded here; `Conditional` (the plain default) decides per call. |
| `b2bua.media_anchoring.rewrite_sdp_connection` | boolean | `true` |  | never read: an anchored call's SDP is always rewritten | Rewrite SDP's c= line to the relay. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.relay_provisional_responses` | boolean | `true` |  | never read: provisional responses are always relayed | Whether to relay provisional (1xx) responses to the caller. |

### `[b2bua.session_timer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.session_timer.enabled` | boolean | `false` | service | live, for new calls | Answer calls with RFC 4028 session timers (`Session-Expires`, `Min-SE`) even when neither side asked for them, so a call whose far end vanished is ended. Off in the plain defaults; on in the SBC's. |
| `b2bua.session_timer.min_se_secs` | integer | `90` | service | live, for new calls | The shortest session interval accepted, in seconds (90 to 7200): a request asking for less is answered 422 with this as `Min-SE`. Default: 90. |
| `b2bua.session_timer.session_expires_secs` | integer | `1800` | service | live, for new calls | The session interval in seconds the node answers with when the caller asks for none or a longer one (90 to 86,400). Default: 1800. |

### `[b2bua.topology_hiding]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.topology_hiding.custom_user_agent` | string or none |  | service | live, for new calls | A Server header put in their place when `hide_user_agent` is on. Unset, none. |
| `b2bua.topology_hiding.hide_contact` | boolean | `false` | service | live, for new calls | Replace a relayed Contact with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_record_route` | boolean | `false` | service | live, for new calls | Replace relayed Record-Route headers with one naming `local_domain`. |
| `b2bua.topology_hiding.hide_user_agent` | boolean | `false` | service | live, for new calls | Remove User-Agent and Server from relayed responses. |
| `b2bua.topology_hiding.hide_via` | boolean | `false` | service | live, for new calls | Keep only the top Via in relayed responses. |
| `b2bua.topology_hiding.local_domain` | string or none |  | service | live, for new calls | The domain the rewritten headers name, e.g. `sbc.example.com`. Unset, the node's own SIP address. |
| `b2bua.topology_hiding.mode` | one of None, Partial, Full | `None` | service | live, for new calls | How much is hidden: `None` (the plain default; nothing below applies), `Partial` or `Full` (the SBC's default). Either of the last two applies the switches below. |

### `[b2bua.transfer]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.transfer.cleanup_on_failure` | boolean | `true` |  | never read: nothing in the code reads it | Clean up the original dialog when a transfer fails. |
| `b2bua.transfer.execute` | boolean | `true` | service | live, for new calls | The node carries out a phone's REFER itself (dials the target, moves the transferred party onto the new leg, parks it for a park code) instead of relaying it to the far phone (`docs/ENTERPRISE_CALLING.md` §3.2). On by default. |
| `b2bua.transfer.loop_detection` | boolean | `true` |  | never read: nothing in the code reads it | Detect transfer loops. |
| `b2bua.transfer.max_transfer_depth` | integer | `5` |  | never read: range-checked, but chained transfers are never counted | The deepest chain of transfers. |
| `b2bua.transfer.policy` | one of Allow, Deny, BlindOnly, AttendedOnly | `Allow` | service | live, for new calls | Which transfers are allowed: `Allow` (the default), `Deny`, `BlindOnly` or `AttendedOnly`. A REFER refused here is answered 403. |
| `b2bua.transfer.rate_limit_per_dialog` | integer | `3` | service | live, for new calls | REFERs one dialog may send within the node's rate window (one second unless set) before it is answered 429. Must be above zero unless `policy` is `Deny`. Default: 3 (5 at the SBC). |
| `b2bua.transfer.send_notify_progress` | boolean | `true` |  | never read: nothing in the code reads it | Send NOTIFY with the transfer's progress. |
| `b2bua.transfer.validate_refer_to` | boolean | `true` |  | never read: nothing in the code reads it | Check the Refer-To URI before forwarding. |

### `[b2bua]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `b2bua.voicemail_server_uri` | string or none (uri) |  | platform | live | SIP URI of the voicemail server a call forwarded to voicemail is sent to, e.g. `sip:vm@voicemail.local`; only its host is used, with the mailbox as the user part. Unset, a call forwarded to voicemail cannot be placed. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `storage.redis_url`, so placement, drain and the admin see this node. Off by default. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `events.auth_token` | string or none | secret | platform | live | Bearer token for the events server's ingest endpoint. |
| `events.server_url` | string or none (url) |  | platform | live | The events server's ingest endpoint (`http://fcp-events-server:8081/ingest`) this node posts its events to. Unset, its events go nowhere. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.api_token` | string or none | secret | service | live | Bearer token for the HTTP API. A public bind requires it. |
| `http.bind_address` | string (address) | `127.0.0.1:8087` | node | restart (not yet live): the socket is bound at startup | Where the HTTP API (health, status, mailboxes, greetings, drain) listens. Loopback by default (`127.0.0.1:8087`); a non-loopback bind needs `api_token`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[media]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `media.codecs` | list of string | `["PCMU","PCMA"]` |  | never read: the codecs offered are the media engine's, answered from each leg's SDP | Codecs to offer. |
| `media.public_ip` | string or none |  | node | restart (socket): the SIP handler, the flow handler and the media manager are made with it at startup | The address put in SDP for this node's RTP, needed behind NAT or in a container. Unset, `sip.local_ip` or the detected address. |
| `media.rtp_port_end` | integer | `20000` | node | restart (not yet live): the RTP port range is allocated at startup | The last UDP port of this node's RTP range. |
| `media.rtp_port_start` | integer | `10000` | node | restart (not yet live): the RTP port range is allocated at startup | The first UDP port of this node's RTP range. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | restart (not yet live): the SIP handler, the mailbox discovery and the events subscriber are made with it at startup | The tenant a call, its mailbox and the mailboxes found in the database are in when nothing names one: the nil tenant unless set. |
| `service.drain_wait_secs` | integer | `0` | service | live | Seconds a drain waits for the callers leaving a message to finish before the node ends what is left (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). Whatever is left at the deadline is hung up, and the message spoken so far is still saved. Zero — the default — is what this binary always did: it stops where it stands. |
| `service.node_id` | string | `voicemail-<random UUID>` |  | bootstrap | This node's id: its row on the Services page and its layer in the store. |
| `service.service_type` | string | `voicemail` |  | bootstrap | The kind of service this node is in cluster membership, `voicemail`: leave it unset. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.local_ip` | string or none |  | node | restart (socket): the transports, the UAC, the SIP handler and the local URI are made with it at startup | The address this node puts in its Contact and SDP. Unset, it is detected from the host's interfaces. |
| `sip.local_uri` | string or none |  | node | restart (socket): the UAC, the SIP handler and the flow handler are made with it at startup | This node's own SIP URI, its From and Contact. Unset, `sip:voicemail@<local_ip>`, with the port when it is not 5060. |
| `sip.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport's limiter is set once, before the first packet | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.tcp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over TCP: where it listens. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure listeners' TLS certificate (PEM). |
| `sip.tls_key_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure listeners' TLS private key (PEM). |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over UDP: where it listens. |
| `sip.ws_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. Needs `tls_cert_path` and `tls_key_path`. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica is set up with it when the pool is made | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis cluster membership heartbeats into, and the node's service beacon (`docs/SERVICES.md`) is written to. Unset, the node is neither a member nor listed. |

### `[stt]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `stt.language` | string | `en-US` | service | restart (not yet live): the recognizer is made at startup with it | The language a recognition is in when it names none, e.g. `en-US`. |
| `stt.provider` | records | secret |  | content: a speech account, `speech_accounts` as a platform row (§2.9, C9) | The engine and its account: `type` is `deepgram`, `openai`, `local` (faster-whisper in a Python worker) or `remote` (the shared `fcp-tts-server`), with its key, model or URL. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `trunks` | records | `[]` |  | content: the `trunks` table, as platform trunks for this kind of node: moved there at the node's first start (C9a) | Platform trunks kept in the file, for calls this node places. |

### `[voicemail]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `voicemail.access_extension` | string or none |  | service | live | The number that reaches the voicemail access menu (e.g. `*98` or `8500`), where a caller hears their messages. Unset, the menu is not reachable here. |
| `voicemail.beep_audio_path` | string or none |  |  | never read: the beep is a generated 1 kHz tone; only a check never run reads it | Path to a beep audio file. |
| `voicemail.default_greeting_path` | string or none (path) |  | node | restart (not yet live): the voicemail service is made with it at startup | The greeting played when a mailbox has none of its own, or its file is not on this node. Unset, or this file missing, a second of silence. |
| `voicemail.default_mailbox_id` | string or none |  | service | live | The mailbox a call reaches when no route matches its number. Unset, none. |
| `voicemail.greetings_dir` | string (path) | `/var/fcp/voicemail/greetings` | node | restart (directory): the voicemail service is made with it at startup | Where greetings are kept: the one directory the admin, call manager and voicemail server share (`docs/VOICEMAIL.md`). Made at startup if missing. |
| `voicemail.max_message_duration` | integer | `300` | service | restart (not yet live): the voicemail service and the mailboxes' flows are made with it at startup | The longest message, in seconds, on this node: a mailbox's own `max_message_duration` is the limit when it is lower, and the flows this server makes for its routes and mailboxes record up to this. Default: 300. |
| `voicemail.max_messages_per_mailbox` | integer | `100` | service | restart (not yet live): the voicemail service is made with it at startup | The most messages a mailbox may hold on this node: a mailbox's own `max_messages` is the limit when it is lower. A full mailbox takes no more. Default: 100. |
| `voicemail.play_beep` | boolean | `true` | service | restart (not yet live): the voicemail service and the mailboxes' flows are made with it at startup | Play a beep (a 1 kHz tone) before recording. On by default. |
| `voicemail.recordings_dir` | string (path) | `/var/fcp/voicemail/recordings` | node | restart (directory): the voicemail service and the media manager's recorder are made with it at startup | Where messages are recorded, under `<tenant>/<mailbox>/`. Made at startup if missing. |
| `voicemail.routes` | records | `[]` |  | content: numbers' destinations, which phone numbers already have (§2.9, C9) | Numbers and the mailbox each reaches: `[[voicemail.routes]]` with `did` and `mailbox_id`. |

## media


### `[ai]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `ai.allowed_endpoints` | list of string | (see the description) | service | restart (not yet live): forge-api's server is built with it at startup | The AI services' URLs an AI session may connect to; any other is refused. Default: forge-core's list. |

### `[auth]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `auth.disable_auth` | boolean | `false` | service | restart (not yet live): forge-api's server is built with it at startup | Let the server start with no `tokens`, which leaves the API open to anyone: for local development only. Without it, a server with no token is refused at startup; with tokens set, it changes nothing. |
| `auth.tokens` | list of string | secret | service | restart (not yet live): forge-api's server is built with it at startup | Bearer tokens a caller must present. None by default: a server with auth on and no token is refused at startup (#367). |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `storage.redis_url`, so the admin sees this node. Off by default. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.allowed_origins` | list of string | `[]` | service | restart (not yet live): forge-api's server is built with it at startup | The origins a browser may call the API from, with `enable_cors`. |
| `http.bind_address` | string (address) | `0.0.0.0:8080` | node | restart (not yet live): the socket is bound at startup | Where the API listens. Default: `0.0.0.0:8080`. |
| `http.enable_cors` | boolean | `false` | service | restart (not yet live): forge-api's server is built with it at startup | Answer cross-origin requests from `allowed_origins`. Off by default. |
| `http.rate_limit_requests` | integer | `120` | service | restart (not yet live): forge-api's server is built with it at startup | Requests one client may make in `rate_limit_window_secs`. Default: 120. |
| `http.rate_limit_window_secs` | integer | `60` | service | restart (not yet live): forge-api's server is built with it at startup | The rate limit's window, in seconds. Default: 60. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[media]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `media.mixer_max_buffer_frames` | integer | `50` | service | restart (not yet live): forge-api's server is built with it at startup | Frames the mixer may buffer per input (1 to 4096). Default: forge-core's, 50. |
| `media.public_ip` | string or none |  |  | never read: forge-api is never given it: its SDP addresses are its own | Public IP for RTP. |
| `media.rtp_port_end` | integer | `20000` | node | restart (not yet live): the RTP port range is allocated at startup | The last UDP port of this node's RTP range. |
| `media.rtp_port_start` | integer | `10000` | node | restart (not yet live): the RTP port range is allocated at startup | The first UDP port of this node's RTP range. |
| `media.xdp_enabled` | boolean | `false` | node | restart (device): the XDP socket is set up at startup | Carry RTP over AF_XDP on `xdp_interface`, for packet rates the kernel's sockets cannot. Off by default. |
| `media.xdp_interface` | string | `lo` | node | restart (device): the XDP socket is set up at startup | The network interface XDP attaches to. Default: `lo`. |
| `media.xdp_mode` | string | `generic` | node | restart (device): the XDP socket is set up at startup | XDP's mode: `generic` (any driver, the default) or `native` (in the driver, faster, where it is supported). |

### `[recording]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `recording.base_dir` | string (path) | `/var/lib/fcp/media/recordings` | node | restart (directory): forge-api's server is built with it at startup | Where session recordings are written. It must be inside `root_jail`. |
| `recording.prompts_dir` | string (path) | `/var/lib/fcp/media/prompts` | node | restart (directory): forge-api's server is built with it at startup | Where pre-recorded prompts and announcements are read from. |
| `recording.root_jail` | string (path) | `/var/lib/fcp/media` | node | restart (directory): forge-api's server is built with it at startup | The directory no recording or prompt path may leave. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.node_id` | string | `media-<random UUID>` |  | bootstrap | This node's id: its row on the Services page and its layer in the store. |
| `service.service_type` | string | `media` |  | bootstrap | The kind of service this node is in cluster membership, `media`: leave it unset. |
| `service.shutdown_timeout_secs` | integer | `30` |  | never read: a stop waits for the API's connections however long they take; the value is only logged | Seconds a stop was to wait for the API's connections to finish. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string or none (url) | secret |  | bootstrap | The platform's PostgreSQL, where this node's shared sections are stored. Unset, the node runs on its file alone. |
| `storage.max_connections` | integer | `10` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. Default: 10. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica is set up with it when the pool is made | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis cluster membership heartbeats into, and the node's service beacon (`docs/SERVICES.md`) is written to. Unset, the node is neither a member nor listed. |

### `[tls]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `tls.bind` | string or none (address) |  | node | restart (not yet live): the socket is bound at startup | Where HTTPS listens, beside HTTP on `[http] bind_address`; it must differ from it. |
| `tls.cert` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The HTTPS certificate (PEM). |
| `tls.enabled` | boolean | `false` | node | restart (not yet live): the HTTPS listener is started, or not, at startup | Serve the API over HTTPS on `bind` as well. Needs `bind`, `cert` and `key`. |
| `tls.key` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The HTTPS private key (PEM). |

## webrtc-gateway


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live, for new calls | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live, for new calls | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live, for new calls | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live, for new calls | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live, for new calls | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live, for new calls | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live, for new calls | Seconds to put in `Retry-After` when refusing. |

### `[auth]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `auth.disable_auth` | boolean | `false` | service | live | Let the gateway start with no `tokens`, which leaves forge-api's media routes open to anyone: for local development only. Without it, a gateway with no token is refused at startup; with tokens set, it changes nothing. |
| `auth.tokens` | list of string | secret | service | live | Operator bearer tokens, for forge-api's routes and the gateway's own. Unset, one random token nobody knows. |

### `[cdr]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cdr.dead_letter_days` | integer | `30` | service | restart (not yet live): the spool and its shipper are started with it | Days the spool keeps records nothing could store before removing them, since they may name people an erasure has to reach. Default: 30. |
| `cdr.fsync_interval_ms` | integer | `100` | service | restart (not yet live): the spool and its shipper are started with it | Milliseconds between syncs of the open spool segment to disk. Default: 100. |
| `cdr.segment_bytes` | integer | `16777216` | service | restart (not yet live): the spool and its shipper are started with it | Bytes a spool segment holds before a new one is started. Default: 16 MiB. |
| `cdr.ship_batch` | integer | `200` | service | restart (not yet live): the spool and its shipper are started with it | Records shipped per batch. Default: 200. |
| `cdr.sink` | one of local, stream | `local` | service | restart (not yet live): the shipper is started at startup | Where records ship: `local` (the default), the node's own database; `stream`, the Redis stream an `fcp-jobs` processor reads, which needs `spool_dir`. |
| `cdr.spool_dir` | string or none (path) |  | node | restart (not yet live): the spool is opened at startup | Where records are spooled before they ship. Unset, records go straight to the processor on a task each and are lost if it refuses them; set it on any node whose records matter. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `storage.redis_url`, so placement and drain see this node and its peers. Off by default. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[conference]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.invite_timeout_secs` | integer | `30` | service | restart (not yet live): the session manager is made with it at startup | Seconds to wait for the conference server's final answer to a join's INVITE before giving up. Default: 30. |
| `conference.node_capacity` | integer | `100` | service | restart (not yet live): the conference placement is made with it at startup | Participants a conference node is assumed to take before placement prefers another. Set it to the call managers' `[b2bua] conference_node_capacity`, so both place alike. Default: 100. |
| `conference.server_uri` | string or none |  | service | restart (not yet live): the conference placement is made with it at startup | The conference server a room join INVITEs when cluster placement is off or finds no node: a host, `host:port`, or a `sip:` URI whose host part is used. Without it, and without a cluster, room joins fail with a clear error. |
| `conference.srtp` | boolean | `true` | service | restart (not yet live): the session manager is made with it at startup | Offer SDES SRTP (`a=crypto`) on the SIP leg. A conference server with `enable_srtp` answers with its key; one without ignores the offer and the leg runs plain RTP. |
| `conference.tenant_id` | string or none |  | service | restart (not yet live): the conference placement and the session records are made with it at startup | The tenant whose rooms this gateway joins, as the conference registry keys them. Lets placement send a join to the node already hosting the room; without it placement goes by load and region alone. |

### `[e911]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `e911.dial_prefixes` | records | `["9"]` |  | content: the tenant's `emergency_configs` (§2.9, C9) | Outside-line prefixes dialled before an emergency number (`9` in `9911`). Default: the platform's list. |
| `e911.emergency_numbers` | records | `["911"]` |  | content: the tenant's `emergency_configs` (§2.9, C9) | Numbers that are emergency calls. Default: the platform's list. |
| `e911.test_numbers` | records | `["933"]` |  | content: the tenant's `emergency_configs` (§2.9, C9) | Numbers that are emergency test calls (933). Default: the platform's list. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.allowed_origins` | list of string | `[]` | service | restart (not yet live): the HTTP routes and their CORS layer are made at startup | The origins a browser may call the API from, with `enable_cors`. |
| `http.bind_address` | string (address) | `0.0.0.0:8080` | node | restart (not yet live): the socket is bound at startup | Where the HTTP (or, with `[tls] enabled`, HTTPS) API listens. Default: `0.0.0.0:8080`. |
| `http.enable_cors` | boolean | `false` | service | restart (not yet live): the HTTP routes and their CORS layer are made at startup | Answer cross-origin requests from `allowed_origins`. Off by default. |
| `http.public_join` | boolean | `false` | service | live | Let `POST /v1/rooms/{room}/join` be called without an operator token. The join token inside the request is what admits the caller (the conference server verifies it); the rate limit bounds abuse. |
| `http.public_url` | string or none (url) |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Where a browser reaches this node — `https://gw2.example.com` — advertised in the cluster heartbeat so a draining peer can send its browsers here (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). `bind_address` is no use for that: it is what the node listens on, often `0.0.0.0`. A gateway that sets nothing takes no handovers, and its own browsers are told to come back where they are — which is right behind a load balancer and wrong without one. |
| `http.rate_limit_requests` | integer | `120` | service | restart (not yet live): the rate limiter is made at startup | Requests one client may make in `rate_limit_window_secs`. Default: 120. |
| `http.rate_limit_window_secs` | integer | `60` | service | restart (not yet live): the rate limiter is made at startup | The rate limit's window, in seconds. Default: 60. |
| `http.serve_join_page` | boolean | `false` | service | live | Serve the built-in join page at `/join` (no credential needed to load it; joining still needs `public_join` or an operator token). |
| `http.trusted_proxies` | list of string | `[]` | service | live | Proxies whose `X-Forwarded-For` names the real client. With none, the connection's own address is the client's — which behind a proxy is the proxy's (`docs/E911_BLOCK_2.md` §6.2). |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[media]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `media.public_ip` | string or none |  | node | restart (socket): the session manager is made with it at startup | The address put in SDP for this node's RTP, needed behind NAT or in a container. Unset, `sip.local_ip` or the detected address. |
| `media.rtp_port_end` | integer | `20000` | node | restart (not yet live): the RTP port range is allocated at startup | The last UDP port of this node's RTP range. |
| `media.rtp_port_start` | integer | `10000` | node | restart (not yet live): the RTP port range is allocated at startup | The first UDP port of this node's RTP range. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.drain_wait_secs` | integer | `0` | service | live | Seconds a drain gives the browsers on this node to move to another one before it ends what is left (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). A room session is told where to go and moves itself; a call to a SIP phone has nowhere to go and is simply waited for. Zero — the default — is what this binary always did: it stops where it stands. |
| `service.node_id` | string | `webrtc-gw-<random UUID>` |  | bootstrap | This node's id: its row on the Services page and its layer in the store. |
| `service.service_type` | string | `webrtc-gateway` |  | bootstrap | The kind of service this node is in cluster membership, `webrtc-gateway`: leave it unset. |
| `service.shutdown_timeout_secs` | integer | `30` |  | never read: a stop waits for the HTTP connections however long they take; the value is only logged | Seconds a stop was to wait for the HTTP connections to finish. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.local_ip` | string or none |  | node | restart (socket): the transports, the UAC and the session manager are made with it at startup | The address this node puts in its Contact and SDP, behind NAT. Unset, it is detected. |
| `sip.local_uri` | string or none |  | node | restart (socket): the session manager is made with it at startup | This node's own SIP URI, e.g. `sip:webrtc-gw@example.com`: its From and Contact. |
| `sip.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport's limiter is set once, before the first packet | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.outbound_proxy` | string or none |  | service | restart (not yet live): the session manager is made with it at startup | The call manager calls go through (`host:port`). A bare destination (`1001`, `911`) is sent as `sip:<destination>@<outbound_proxy>`, and an emergency call always is; without it the gateway refuses emergency calls. |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `0.0.0.0:5060` | node | restart (socket): the socket is bound at startup | SIP over UDP: where it listens. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis cluster membership heartbeats into, the node's service beacon is written to and, with `[cdr] sink = "stream"`, session records are shipped to. Unset, none of them. |

### `[tls]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `tls.cert` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The HTTPS certificate (PEM). |
| `tls.enabled` | boolean | `false` | node | restart (not yet live): HTTPS or HTTP is chosen at startup | Serve the API over HTTPS on `[http] bind_address` instead of HTTP. Needs `cert` and `key`. |
| `tls.key` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The HTTPS private key (PEM). |

### `[webrtc.browser_ice_servers[]]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `webrtc.browser_ice_servers[].credential` | string or none | secret | service | restart (not yet live): the session manager is made with it at startup | The TURN server's credential for browsers. |
| `webrtc.browser_ice_servers[].urls` | list of string |  | service | restart (not yet live): the session manager is made with it at startup | `stun:host:port`, `turn:host:port?transport=udp`, `turns:…`. |
| `webrtc.browser_ice_servers[].username` | string or none |  | service | restart (not yet live): the session manager is made with it at startup | The TURN server's username for browsers. |

### `[webrtc]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `webrtc.gather_timeout_ms` | integer | `1500` | service | restart (not yet live): the session manager is made with it at startup | Milliseconds to wait for candidate gathering (the STUN round trip) before the offer is built, so server-reflexive candidates ride in the offer rather than being trickled: the browser never fetches the gateway's candidates after the offer. Default: 1500. |
| `webrtc.ice_timeout_secs` | integer | `30` | service | restart (not yet live): the session manager is made with it at startup | Seconds a browser has to complete ICE and DTLS after the offer before the session is failed. Default: 30. |
| `webrtc.inactivity_timeout_secs` | integer | `30` | service | restart (not yet live): the session manager is made with it at startup | Seconds a connected browser may send nothing (no RTP, no RTCP) before its session is ended as gone. Default: 30. |
| `webrtc.stun_servers` | list of string | `["stun:stun.l.google.com:19302"]` | service | restart (not yet live): the session manager is made with it at startup | STUN servers (`stun:host:port`) the gateway's own ICE agent asks for a server-reflexive candidate — what a browser on the far side of a NAT reaches when the gateway has no public interface. |

### `[webrtc.turn_servers[]]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `webrtc.turn_servers[].password` | string | secret | service | restart (not yet live): the session manager is made with it at startup | The password of the TURN server's long-term credential. |
| `webrtc.turn_servers[].uri` | string |  | service | restart (not yet live): the session manager is made with it at startup | `turn:host:port` (UDP). |
| `webrtc.turn_servers[].username` | string |  | service | restart (not yet live): the session manager is made with it at startup | The username of the TURN server's long-term credential. |

## tts


### `[auth]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `auth.allow_unauthenticated` | boolean | `false` | service | live | Serve callers without a token; meant for a loopback bind, and warned of on any other. Off by default. |
| `auth.tokens` | list of string | secret | service | live | Bearer tokens a caller must present (a call manager's or the IVR's `tts_remote_token`); several may be listed, to rotate one. With none, `allow_unauthenticated` must be set. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `redis_url`, so the admin and peers see this node. Off by default; the service beacon is written either way. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.redis_url` | string (url) | secret |  | bootstrap | The Redis membership heartbeats into, and the service beacon (`docs/SERVICES.md`) whether or not this node is a member. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.bind_address` | string (address) | `127.0.0.1:8093` | node | restart (not yet live): the socket is bound at startup | Where the speech API (`/v1/synthesize`, `/v1/transcribe`, health) listens. Loopback by default. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `pretty` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.node_id` | string | `tts-<random UUID>` |  | bootstrap | This node's id: its row on the Services page and its layer in the store. |
| `service.service_type` | string | `tts` |  | bootstrap | The kind of service this node is in cluster membership, `tts`: leave it unset. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string or none (url) | secret |  | bootstrap | The platform's PostgreSQL, where tenants' speech settings, accounts, usage and caps are read; `FCP_TTS_DATABASE_URL` wins. Unset, every tenant is spoken with this file's providers and defaults, and nothing is counted. |

### `[stt]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `stt.default_provider` | string or none |  | service | restart (not yet live): the recognizers are made at startup | The recognizer (a key of `providers`) a request naming none is sent to, when the tenant has chosen none of its own. Needed when there are several; with one, that one. |
| `stt.language` | string | `en-US` | service | restart (not yet live): the recognizers are made at startup with it | The language (BCP 47) a request naming none is heard in. |
| `stt.providers` | records | `{}` |  | content: platform rows of `speech_accounts`, keys sealed, at Speech › Platform providers (C9e) | The platform's recognizers, by name: `[stt.providers.<name>]` with a `type` (`deepgram`, `openai`, `local`, `remote`) and that type's keys. |

### `[tts]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `tts.cache_dir` | string (path) | `/tmp/fcp/tts_cache` | node | restart (directory): every provider's cache is opened at startup, and the beacon measures it | Where synthesized audio is cached on this node, shared by every provider. |
| `tts.cache_max_size_mb` | integer | `1000` | node | restart (not yet live): every provider's cache is opened at startup with it | The most each provider's cache may hold, in megabytes. A tenant's own account caches under `accounts/<id>` with a tenth of it, at least 50. |
| `tts.default_language` | string | `en-US` | service | restart (not yet live): the providers are made at startup with it, and the server keeps it | The language (BCP 47, e.g. `en-US`) a request naming none is spoken in. |
| `tts.default_provider` | string | `piper` | service | restart (not yet live): the providers are made at startup and the default checked among them | The provider (by `name` in `providers`) a request naming none is spoken with, when the tenant has chosen none of its own. |
| `tts.default_voice` | string or none |  | service | restart (not yet live): the providers are made at startup with it, and the server keeps it | The voice a request naming none is spoken in; unset, the provider's own default. |
| `tts.providers` | records | `[]` |  | content: platform rows of `speech_accounts`, keys sealed, at Speech › Platform providers (C9e) | The platform's speech providers, each `[[tts.providers]]` with a `name`, a `type` (`piper`, `local`/`kokoro`, `openai`, `google_cloud`, `elevenlabs`, `azure`, `aws_polly`) and that type's keys. |

## presence


### `[admission]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `admission.drain_register_expiry_secs` | integer or none |  | service | live, for new calls | The longest registration a draining node grants, so a device comes back soon and is placed on a node that is serving. Zero keeps what the device asked for; unset is 60 seconds. |
| `admission.max_concurrent_calls` | integer or none |  | node | live, for new calls | Calls this node may carry at once. |
| `admission.max_concurrent_registrations` | integer or none |  | node | live, for new calls | Registrations this node may hold. |
| `admission.max_cps` | integer or none |  | node | live, for new calls | Calls this node may start in one second. |
| `admission.max_register_cps_per_aor` | integer or none |  | service | live, for new calls | REGISTERs a second for one AOR, across addresses. |
| `admission.max_register_cps_per_source` | integer or none |  | service | live, for new calls | REGISTERs a second from one source address. A challenged registration is two REGISTERs, so a limit of `n` admits `n / 2` registrations a second from one address. Unset is 50 ([`DEFAULT_REGISTER_CPS_PER_SOURCE`]), the one limit on by default (#314); `0` is none. Peers that carry many devices (an SBC in front, a site's link, another node) are exempt. |
| `admission.retry_after_secs` | integer or none |  | service | live, for new calls | Seconds to put in `Retry-After` when refusing. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership through `storage.redis_url`, so the admin and peers see this node. Off by default; the service beacon is written either way. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[http]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `http.api_token` | string or none | secret | service | live | Bearer token for every HTTP route but health. A public bind requires it. |
| `http.bind_address` | string (address) | `127.0.0.1:8080` | node | restart (not yet live): the socket is bound at startup | Where the HTTP API (health, status, drain, webhooks, XCAP) listens. Loopback by default (`127.0.0.1:8080`); a non-loopback bind needs `api_token`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[presence]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `presence.cleanup_interval_secs` | integer | `60` | service | live | Seconds between sweeps of expired watchers and publications. Default: 60. |
| `presence.default_subscription_expiry_secs` | integer | `3600` | service | live | Seconds a subscription lasts when the SUBSCRIBE names no expiry. Default: 3600. |
| `presence.max_presentities` | integer | `10000` | service | live | Presentities the node tracks at once; past it a new one is refused. Default: 10000 (before C6, 0 when the whole `[presence]` table was left out, `docs/CONFIGURATION_IN_DATABASE.md` §1.4). |
| `presence.max_subscriptions` | integer | `10000` |  | never read: nothing limits subscriptions by it; the service's limit is `max_presentities` | Subscriptions the node holds at most. |

### `[redis]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `redis.node_id` | string or none |  |  | bootstrap | This node's identity on the Pub/Sub, so it ignores its own messages. Unset, `service.node_id`. |
| `redis.url` | string (url) | secret |  | bootstrap | The Redis presence is published to and heard from by the other presence servers. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | restart (not yet live): handed to the presence handler and the HTTP API at startup | The tenant a request is taken to be in when its domain names none: the nil tenant unless set. |
| `service.drain_wait_secs` | integer | `0` | service | live | Seconds a drain waits for this node's watchers to subscribe somewhere else before it ends the subscriptions it still holds (`docs/CAPACITY_AND_SURVIVABILITY.md` §6). A draining node grants short subscriptions, so they come back within the minute. Zero — the default — is what this binary always did: it stops where it stands, telling every watcher as it goes. |
| `service.node_id` | string | `presence-<random UUID>` |  | bootstrap | This node's id: its row on the Services page, its layer in the store, and its Pub/Sub identity unless `redis.node_id` says another. |
| `service.service_type` | string | `presence` |  | bootstrap | The kind of service this node is in cluster membership, `presence`: leave it unset. |
| `service.shutdown_timeout_secs` | integer | `10` |  | never read: the server stops when its drain ends (`drain_wait_secs`); nothing waits on this | Seconds to wait for a clean shutdown. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.auth_block_secs` | integer | `900` | service | live | How long a source that failed authentication too often is blocked, in seconds (1 to 86,400). |
| `sip.auth_enabled` | boolean | `true` | service | live | Challenge SUBSCRIBE and PUBLISH with SIP digest authentication. On by default; must be on for a non-loopback bind. |
| `sip.digest_uri_check` | boolean | `true` | service | live | Whether a digest must be signed for the Request-URI it arrives on (RFC 3261 §22.4). On, one signed for another URI is answered `400`; off, it is logged and accepted — for a client or a proxy on the way that signs another form of the address (SIPp signs `sip:<host>:<port>` unless given `-auth_uri`). |
| `sip.local_ip` | string or none |  | node | restart (socket): the transports, the UAC and the local URI are made with it at startup | The address this node puts in its Contact and Via, and advertises in cluster membership. Unset with an unspecified bind (`0.0.0.0`), it is detected from the host's interfaces. |
| `sip.local_uri` | string or none |  | node | restart (socket): the UAC and the local URI are made with it at startup | This node's own SIP URI, its From and Contact on the NOTIFYs it sends. Unset, `sip:presence@<local_ip>` with the UDP port unless it is 5060. |
| `sip.max_auth_failures_per_source` | integer | `20` | service | live | Failed digest authentications from one source address within a minute before it is blocked for `auth_block_secs`: nothing from it is read until the block ends. Only wrong credentials answering a challenge this node issued count, and never from a source exempt from `max_messages_per_source`. `0` blocks nobody (`docs/EDGE_SECURITY.md` §2.8). |
| `sip.max_messages_per_source` | integer | `200` | service | restart (not yet live): the SIP transport's limiter is set once, before the first packet | Messages a second one source address may send this node's SIP ports (UDP packets, TCP/TLS/WebSocket frames); over it the rest of the second is dropped unread. `0` is no limit. The sources in `trusted_sources` are exempt, and so are this node's other trusted peers (live cluster members; where the node has them, its trusted edges and trunks) — a peer that carries many parties' traffic passes this rate with ordinary load. |
| `sip.realm` | string | `fcp.local` | platform | live | The SIP realm digests are made in: the platform's, the same as the registrars' and call managers' `[registrar] realm` and the admin's `[sip] realm`. Each binary reads its own copy today; the admin's is the one the stored hashes are made in, so a realm that differs here fails digest authentication. Default: `fcp.local`. |
| `sip.tcp_bind` | string (address) | `127.0.0.1:5060` | node | restart (socket): the socket is bound at startup | SIP over TCP: where it listens. Default: `127.0.0.1:5060`. |
| `sip.tls_cert_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure WebSocket listener's TLS certificate (PEM). |
| `sip.tls_key_path` | string or none (path) |  | node | restart (not yet live): the listener's TLS identity is loaded at startup | The secure WebSocket listener's TLS private key (PEM). |
| `sip.trusted_sources` | list of string | `[]` | service | live | Addresses and CIDR ranges exempt from `max_messages_per_source`: the nodes and edges in front of this one that the cluster does not list (an SBC, a load balancer, the containers of one host). |
| `sip.udp_bind` | string (address) | `127.0.0.1:5060` | node | restart (socket): the socket is bound at startup | SIP over UDP: where it listens. Default: `127.0.0.1:5060`; a non-loopback bind needs `auth_enabled`. |
| `sip.ws_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over WebSocket: where it listens; unset, it does not. |
| `sip.wss_bind` | string or none (address) |  | node | restart (socket): the socket is bound at startup | SIP over secure WebSocket: where it listens; unset, it does not. Needs `tls_cert_path` and `tls_key_path`. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL. |
| `storage.max_connections` | integer | `50` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. Default: 50. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica is set up with it when the pool is made | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |
| `storage.redis_url` | string or none (url) | secret |  | bootstrap | The Redis cluster membership heartbeats into, and the node's service beacon (`docs/SERVICES.md`) is written to. Unset, the node is neither a member nor listed. |

### `[webhooks]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `webhooks.base_delay_ms` | integer | `1000` | service | restart (not yet live): the webhook dispatcher is made at startup with it | Milliseconds before a failed delivery's first retry, doubled each time. Default: 1000. |
| `webhooks.enabled` | boolean | `false` | service | restart (not yet live): the webhook dispatcher is started, or not, at startup | Deliver presence events to the webhooks registered at `/v1/webhooks`. Off by default. |
| `webhooks.max_delay_ms` | integer | `30000` | service | restart (not yet live): the webhook dispatcher is made at startup with it | The longest wait between retries, in milliseconds. Default: 30000. |
| `webhooks.max_retries` | integer | `3` | service | restart (not yet live): the webhook dispatcher is made at startup with it | Times a failed delivery is tried again. Default: 3. |

### `[xcap]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `xcap.enabled` | boolean | `true` | service | restart (not yet live): the HTTP routes are made at startup | Serve XCAP at `root_path`. On by default. Off, `root_path` is ignored and XCAP is still served at `/xcap-root`: the setting moves it, it does not turn it off. |
| `xcap.root_path` | string | `/xcap-root` | service | restart (not yet live): the HTTP routes are made at startup | The path XCAP is served under, on the HTTP API and behind its `api_token`. Default: `/xcap-root`. |

## admin


### `[api]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.allow_public_signup` | boolean | `false` | platform | live | Let anyone sign a new tenant up at `/api/v1/auth/signup`. Off by default; needs `auth_token`. |
| `api.auth_enabled` | boolean | `true` | service | restart (lifeline): a lifeline (§2.8): taken at the admin's restart, so a mistake cannot lock out the admin in use | Require a token or a signed-in session on the API. On by default; must be on for a non-loopback bind, and needs `auth_token`. |
| `api.auth_token` | string or none | secret | platform | restart (lifeline): a lifeline (§2.8): taken at the admin's restart, so a mistake cannot lock out the admin in use | The static platform-administrator token. Required while `auth_enabled`; with no `[api]` table at all, a random one is made at each start. Sessions are signed with a key derived from it while `[api.session] signing_key` is unset. `FCP_ADMIN_AUTH_TOKEN` wins. |
| `api.bind_address` | string (address) | `127.0.0.1:8080` | node | restart (lifeline): the socket is bound at startup | Where the API and UI listen. Loopback by default (`127.0.0.1:8080`); a non-loopback bind needs `auth_enabled` and `auth_token`. |

### `[api.captures]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.captures.directory` | string or none (path) |  | node | live | Where apps' captures are kept on this admin's disk; with a bucket, where an upload is staged before it goes up (the system's temporary directory when unset). |

### `[api.captures.s3]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.captures.s3.access_key_id` | string or none | secret | platform | live | The access key. Unset, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN` from the environment. |
| `api.captures.s3.bucket` | string |  | platform | live | The bucket. |
| `api.captures.s3.endpoint` | string or none (url) |  | platform | live | The store's base URL; AWS's regional endpoint when unset. |
| `api.captures.s3.path_style` | boolean | `false` | platform | live | Address the bucket in the path rather than the host name; most self-hosted stores want this. |
| `api.captures.s3.prefix` | string or none |  | platform | live | What every key starts with: `firmware/` for images, `captures/` for captures, `hls/` for a webinar's streams, unless set. |
| `api.captures.s3.region` | string | `us-east-1` | platform | live | The bucket's region, signed into each request. |
| `api.captures.s3.secret_access_key` | string or none | secret | platform | live | The secret of `access_key_id`. |
| `api.captures.s3.session_token` | string or none | secret | platform | live | A session token for temporary credentials. |

### `[api]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.deployment_mode` | one of carrier, service_provider, enterprise | `enterprise` | platform | live | Which permissions exist: `carrier` (routing and trunking for an ITSP), `service_provider` (many tenants, with the carrier's features) or `enterprise` (one organization's PBX, the default). |

### `[api.firmware]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.firmware.directory` | string or none (path) |  | node | live | Where firmware images are kept on this admin's disk; with a bucket, where an upload is staged before it goes up (the system's temporary directory when unset). |
| `api.firmware.max_image_mb` | integer | `1024` | platform | live | The largest firmware image that may be uploaded, in megabytes (1 to 16384). Default: 1024. |

### `[api.firmware.s3]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.firmware.s3.access_key_id` | string or none | secret | platform | live | The access key. Unset, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN` from the environment. |
| `api.firmware.s3.bucket` | string |  | platform | live | The bucket. |
| `api.firmware.s3.endpoint` | string or none (url) |  | platform | live | The store's base URL; AWS's regional endpoint when unset. |
| `api.firmware.s3.path_style` | boolean | `false` | platform | live | Address the bucket in the path rather than the host name; most self-hosted stores want this. |
| `api.firmware.s3.prefix` | string or none |  | platform | live | What every key starts with: `firmware/` for images, `captures/` for captures, `hls/` for a webinar's streams, unless set. |
| `api.firmware.s3.region` | string | `us-east-1` | platform | live | The bucket's region, signed into each request. |
| `api.firmware.s3.secret_access_key` | string or none | secret | platform | live | The secret of `access_key_id`. |
| `api.firmware.s3.session_token` | string or none | secret | platform | live | A session token for temporary credentials. |

### `[api]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.managed_by` | string or none (url) |  | platform | restart (not yet live): what a site refuses, and its realm and link, are set up at startup | The cloud this admin is a site of (`docs/HYBRID_CONTROL_PLANE.md` §4): the address of the cloud's admin, shown when a write to an object the link keeps in sync — the tenant, users, devices, numbers, routes, trunks, flows and the rest — is refused here. Unset at the cloud and in a deployment that is nobody's site. |

### `[api.provisioning]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.provisioning.ntp_server` | string or none |  | platform | live | The time server phones use; unset, `pool.ntp.org`. |
| `api.provisioning.public_url` | string or none (url) |  | platform | live | Where phones reach this admin, e.g. `https://pbx.example.com`, for the `provisioning_url` a template can hand them. Unset, `[api.sso] public_url`, then the address the request came to. In the settings store it is `api.sso.public_url`, the platform's one public URL (`docs/CONFIGURATION_IN_DATABASE.md` §2.10). |
| `api.provisioning.sip_port` | integer or none |  | platform | live | Its port; unset, 5061 for TLS and 5060 otherwise. |
| `api.provisioning.sip_server` | string or none |  | platform | live | The address phones register to, e.g. `sip.example.com`; unset, the SIP realm. |
| `api.provisioning.sip_transport` | string or none |  | platform | live | `udp` (the default), `tcp` or `tls`, in lower case. |

### `[api]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.provisioning_auth_token` | string or none |  |  | never read: phones fetch from the tenant's provisioning URL since v0.25.323 (`docs/PROVISIONING.md` §9) | The old provisioning route's shared token. |
| `api.provisioning_require_https` | boolean | `true` | platform | live | Serve provisioning only over HTTPS (as `X-Forwarded-Proto` says): its responses may carry SIP credentials. On by default; `FCP_ADMIN_PROVISIONING_NO_HTTPS` turns it off. |

### `[api.rate_limit]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.rate_limit.enabled` | boolean | `true` | platform | live | Limit API tokens at all. On by default. |
| `api.rate_limit.per_tenant_per_minute` | integer | `3000` | platform | live | Requests all of one tenant's tokens together may make a minute. Default: 3000. |
| `api.rate_limit.per_token_per_minute` | integer | `600` | platform | live | Requests one token may make a minute. Default: 600. |

### `[api.redirection]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.redirection.poly_ztp_url` | string (url) | `https://ztpconsole.polycom.com/inboundservlet/GenericServlet` | platform | live | Poly's zero-touch provisioning (ZTP) API. Default: Poly's own. |
| `api.redirection.yealink_rps_url` | string (url) | `https://api-dm.yealink.com:8443` | platform | live | Yealink's redirection and provisioning service (RPS) API. Default: Yealink's own. |

### `[api.session]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.session.access_ttl_secs` | integer | `900` | platform | live | Seconds an access token lasts (60 to 3600); the UI refreshes it before then. |
| `api.session.previous_signing_keys` | list of string | secret | platform | restart (lifeline): a lifeline (§2.8): taken at the admin's restart, so a mistake cannot lock out the admin in use | Keys a rotation replaced: tokens they signed are still accepted until they expire, so a rotation signs nobody out. In the settings store one platform secret, read by the events server as `[auth] previous_session_signing_keys`; from files, it must list the same. |
| `api.session.signing_key` | string or none | secret | platform | restart (lifeline): a lifeline (§2.8): taken at the admin's restart, so a mistake cannot lock out the admin in use | The key access tokens are signed with, 32 characters or more and not `api.auth_token`; `FCP_ADMIN_SESSION_SIGNING_KEY` wins. In the settings store one sealed platform secret, read by the events server as `[auth] session_signing_key` (`docs/CONFIGURATION_IN_DATABASE.md` §2.10); from files, the events server's must say the same, or it refuses signed-in browsers. Unset, it is derived from `api.auth_token`, and changing that token signs everyone out. A lifeline: taken at the admin's restart. |
| `api.session.ttl_secs` | integer | `43200` | platform | live | Seconds a session lasts, however often it is refreshed: at least `access_ttl_secs`, at most 30 days. |

### `[api.sso]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `api.sso.allow_private_issuers` | boolean | `false` | platform | live | Let an issuer be a private or loopback address, over plain HTTP: a lab's own provider. Off, an issuer must be public and HTTPS. |
| `api.sso.public_url` | string or none (url) |  | platform | live | Where browsers reach this admin, e.g. `https://pbx.example.com`: a provider sends them back to `<public_url>/api/v1/auth/sso/callback`, the address registered with it. Unset, nobody signs in through a provider (they can still be configured). The platform's public URL: in the settings store one setting, read as `[api.provisioning] public_url` too and as the events server's and the link's `[voicemail_email] public_url` (`docs/CONFIGURATION_IN_DATABASE.md` §2.10). |

### `[backup]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `backup.token` | string or none | secret | platform | live | Its `[http] token`; `FCP_ADMIN_BACKUP_TOKEN` wins. |
| `backup.url` | string (url) |  | platform | live | The backup service's API (`http://fcp-backup:8096`). |

### `[call_manager]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `call_manager.auth_token` | string or none | secret | platform | restart (not yet live): the call manager clients for previews, supervision and pushes are made at startup | That call manager's `[http] api_token`; `FCP_ADMIN_CALL_MANAGER_AUTH_TOKEN` wins. |
| `call_manager.url` | string or none (url) |  | platform | restart (not yet live): the call manager clients for previews, supervision and pushes are made at startup | A call manager's HTTP API (`http://fcp-call-manager:8084`). Unset, a healthy, non-draining call manager is found through `[cluster]`. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `call_recordings_dir` | string or none (path) |  | node | restart (directory): the directory is handed to the API, the retention sweep and the disk measure at startup | Where call recordings are, mounted at the path the recording hosts write under. Recordings are deleted by their rows; the reaper removes the files from here. Unset, the reaper removes no recording files here. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.key_prefix` | string | `fcp:` | platform | restart (store): the Redis connection is made with it at startup | The nodes' Redis key prefix. Default: `fcp:`; the other nodes' must be the same. |
| `cluster.redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis: membership for the Cluster page, the service beacon and the Services and Logs pages, rate limits counted across admins, and sign-in security sent to every node. Unset, all of those are off here. |

### `[compliance]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `compliance.export_ttl_days` | integer | `7` | platform | restart (not yet live): the subject-request runner is started with it | Days a finished export's bundle can be downloaded. |
| `compliance.exports_dir` | string (path) | `/var/lib/fcp/exports` | node | restart (directory): the subject-request runner is started with it | Where subject export bundles are written; the API serves them from here, so every admin replica mounts the same directory. Default: `/var/lib/fcp/exports`. |
| `compliance.poll_secs` | integer | `30` | service | restart (not yet live): the subject-request runner is started with it | Seconds between looks for subject requests to run. Default: 30; at least 5. |

### `[conference]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `conference.auth_token` | string or none | secret | platform | live | That API's bearer token, when it has `http.auth_enabled`. |
| `conference.gateway_url` | string or none (url) |  | platform | live | The WebRTC gateway's public base URL (`https://meet.example.com`). With it, a minted token comes with the link to the gateway's join page, and the UI's "Join in browser" opens it. |
| `conference.join_secret` | string or none | secret | platform | live | The secret browser join tokens are signed with: every conference server's `conference.join_secret` must be the same, and theirs is what checks a token. Without it the join-token endpoints answer 503. |
| `conference.server_url` | string or none (url) |  | platform | live | A conference server's HTTP API (`http://fcp-conference-server:8090`). Any conference node will do: it applies an operation when it hosts the room and otherwise forwards it to the nodes that do. |

### `[e911.validator]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `e911.validator.name` | string or none |  | platform | restart (not yet live): the address validator is made at startup | What a validated address is marked by; the provider's name by default, so several deployments' answers stay distinguishable. |
| `e911.validator.provider` | string | `basic` | platform | restart (not yet live): the address validator is made at startup | `basic` (completeness and structure, no external call; the default) or `http`. |
| `e911.validator.timeout_secs` | integer | `5` | platform | restart (not yet live): the address validator is made at startup | Seconds to wait for the provider; an administrator is waiting. Default: 5; at least 1. |
| `e911.validator.token` | string or none | secret | platform | restart (not yet live): the address validator is made at startup | The bearer token for that URL. A value sealed with the deployment's encryption at rest (`enc:v1:…`, from `POST /api/v1/system/encryption/seal`) is opened at startup. |
| `e911.validator.token_file` | string or none (path) |  | node | restart (not yet live): the address validator is made at startup | A file holding that token instead (a mounted secret). Wins over `token`; its contents may also be sealed. |
| `e911.validator.url` | string or none (url) |  | platform | restart (not yet live): the address validator is made at startup | Where `http` posts the address. Required with `provider = "http"`. |

### `[events]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `events.auth_token` | string or none | secret | platform | restart (not yet live): the events client, subscriber and publishers are made at startup | The events server's `[auth] token`; `FCP_ADMIN_EVENTS_AUTH_TOKEN` wins. |
| `events.server_url` | string or none (url) |  | platform | restart (not yet live): the events client, subscriber and publishers are made at startup | The events server's ingest endpoint (`http://fcp-events-server:8081/ingest`): this admin's events, people's presence, the Services page's up and down, and sites' events and records are posted there, and the Events pages read from it. Unset, they stay in this process, and sites' events are not forwarded. `FCP_ADMIN_EVENTS_SERVER_URL` wins: an admin on another network than the services pins its own (the compose stack's bridge). |

### `[link]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `link.bind` | string (address) | `127.0.0.1:8447` | node | restart (not yet live): the socket is bound at startup | Where enrolled links heartbeat, sync and ship records, under mutual TLS. Default: `127.0.0.1:8447`. |
| `link.ca_dir` | string (path) | `/var/lib/fcp/link-ca` | node | restart (not yet live): the link CA is loaded, or made, at startup | Where the link CA lives (`link-ca.crt`, `link-ca.key`), made on first start when absent. Every admin serving links must hold the same CA. Default: `/var/lib/fcp/link-ca`. |
| `link.cert` | string or none (path) |  | node | restart (not yet live): the link listeners' TLS identity is loaded at startup | The link listeners' certificate (PEM). Required when `enabled`. |
| `link.certificate_days` | integer | `365` | platform | restart (not yet live): the link listeners are made with it at startup | Days a site's certificate is good for. Default: 365; at least 1. |
| `link.enabled` | boolean | `false` | service | restart (not yet live): the link listeners are started, or not, at startup | Let sites enroll here and keep their links. Off by default. On, `cert` and `key` must be set. |
| `link.enroll_bind` | string (address) | `127.0.0.1:8446` | node | restart (not yet live): the socket is bound at startup | Where links enroll, over TLS. Default: `127.0.0.1:8446`. |
| `link.heartbeat_interval_secs` | integer | `30` | platform | restart (not yet live): the link listeners are made with it at startup | Seconds links are told to heartbeat every. Default: 30. |
| `link.heartbeat_stale_secs` | integer | `90` | platform | restart (not yet live): the link listeners are made with it at startup | Seconds without a heartbeat after which a site's link is down. Default: 90; more than `heartbeat_interval_secs`. |
| `link.key` | string or none (path) |  | node | restart (not yet live): the link listeners' TLS identity is loaded at startup | The link listeners' private key (PEM). Required when `enabled`. |
| `link.sip_host` | string or none |  | platform | restart (not yet live): the link listeners are made with it at startup | Where a site's calls reach the cloud: the cloud SBC's SIP-over-TLS address, `host:port`, as the site's call manager dials it (`docs/HYBRID_CONTROL_PLANE.md` §3.6). Set, every site enrolled here is given a link trunk to it; unset, sites sync configuration and carry no calls across. |
| `link.sip_realm` | string | `fcp.local` | platform | restart (not yet live): the link listeners are made with it at startup | The realm the cloud SBC challenges a site's registration with: its `external_domain`. The link trunk's credentials are made in it. Default: `fcp.local`. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `profile_pictures_dir` | string or none (path) |  | node | restart (directory): the directory is handed to the API, the retention sweep and the disk measure at startup | Where users' profile pictures are kept. Unset, `/tmp/fcp/profile-pictures`. |
| `prompts_dir` | string or none (path) |  | node | restart (directory): the directory is handed to the API, the retention sweep and the disk measure at startup | Where audio prompts (IVR, voicemail, system prompts) are kept. Unset, `/tmp/fcp/audio/prompts`. |

### `[pstn]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pstn.edge_uris` | list of string | `[]` | platform | restart (not yet live): the provider connections and their sweeps are made at startup | FCP's SIP edge as providers reach it, in order (`sip:sip1.example.com:5061;transport=tls`): normally the SBC or the proxy in front of the call managers (§3.3). No connection is made without it. |

### `[pstn.providers]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pstn.providers.telnyx_api_url` | string (url) | `https://api.telnyx.com` | platform | restart (not yet live): the provider connections and their sweeps are made at startup | Telnyx's API (requests go to `/v2/…` under it). |
| `pstn.providers.twilio_api_url` | string (url) | `https://api.twilio.com` | platform | restart (not yet live): the provider connections and their sweeps are made at startup | Twilio's 2010-04-01 API (accounts, numbers, addresses, credential lists). |
| `pstn.providers.twilio_pricing_url` | string (url) | `https://pricing.twilio.com` | platform | restart (not yet live): the provider connections and their sweeps are made at startup | Twilio's Pricing API. |
| `pstn.providers.twilio_trunking_url` | string (url) | `https://trunking.twilio.com` | platform | restart (not yet live): the provider connections and their sweeps are made at startup | Twilio's Elastic SIP Trunking API. |

### `[pstn.ranges]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pstn.ranges.telnyx` | list of string or none (cidr) |  | platform | restart (not yet live): the provider connections and their sweeps are made at startup | Where Telnyx's calls come from, as CIDRs or addresses; unset, the built-in list. |
| `pstn.ranges.twilio` | list of string or none (cidr) |  | platform | restart (not yet live): the provider connections and their sweeps are made at startup | Where Twilio's calls come from, as CIDRs or addresses; unset, the built-in list. |

### `[pstn]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `pstn.tls` | boolean or none |  | platform | restart (not yet live): the provider connections and their sweeps are made at startup | TLS and SRTP to providers. Unset, on when every edge URI asks for TLS (Q4); an account's own `tls` overrides either. |

### `[retention]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `retention.deleted_voicemail_grace_days` | integer | `7` | platform | restart (not yet live): the retention sweep is started with it | Days after a user deleted a voicemail message before it is removed. Default: 7. |
| `retention.extra_file_roots` | list of string | `[]` | node | restart (not yet live): the retention sweep is started with it | More directories orphan files may be removed from (a queue's recording directory mounted here, a voicemail server's). |
| `retention.orphan_files_days` | integer or none |  | platform | restart (not yet live): the retention sweep is started with it | Remove files in the recordings, voicemail, greetings and profile picture directories (and `extra_file_roots`) that no row names once they are this many days old. Unset leaves them. |
| `retention.system_trace_days` | integer or none | `7` | platform | restart (not yet live): the retention sweep is started with it | Remove SIP traces of no tenant's call after this many days: 7 unset, kept for good at 0. Left unbounded, a D8 server's table grew to 30 GB from a scanner's REGISTERs and filled the disk. |
| `retention.tenant_trace_days` | integer or none | `30` | platform | restart (not yet live): the retention sweep is started with it | Remove a tenant's own SIP and flow traces after this many days when its compliance policy sets no window of its own: 30 unset, kept for good at 0. Before v0.25.638 a tenant's traces were kept until it set one, so one busy tenant could fill the disk as the scanner did. |

### `[security]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `security.lockout_duration_secs` | integer | `1800` | platform | live | Seconds an account stays locked, when System › Sign-in security has stored none. Default: 1800. |
| `security.max_failed_attempts` | integer | `5` | platform | live | Failed web sign-ins before an account is locked, when System › Sign-in security has stored none. Default: 5. |
| `security.password_expiration_days` | integer or none |  | platform | live | Days a password lasts before it must be changed; unset or 0, for ever. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.default_tenant_id` | string | `00000000-0000-0000-0000-000000000000` | platform | restart (not yet live): the tenant an operation naming none is in is set across the API at startup | The tenant an operation naming none is taken to be in, and whose trunks the health probe watches: the nil tenant unless set. |
| `service.node_id` | string | `admin-<random UUID>` |  | bootstrap | This node's id: its row on the Services page, its layer in the store, and the actor its sweeps are recorded as. |
| `service.service_type` | string | `admin` |  | never read: the binary is always the admin | Service type (always "admin"). |

### `[services]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `services.forget_after_days` | integer | `7` | platform | restart (not yet live): the services sweep is started with it | Days a service may be down before its record is dropped from the Services page. Default: 7. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where this admin keeps the settings it last applied, to start on when what the store holds for it is refused (mode 600; it holds its secrets). Unset, `<node id>.settings.json` beside its configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of the admin's settings imported with its own file at its first start, as a node's (`docs/CONFIGURATION_IN_DATABASE.md` C8b): the settings a deployment ships, so the admin's file holds only its bootstrap. `${NAME}` in it is the environment's value at that first start, imported as a value. A relative path is beside the admin's file. |
| `settings.node_token` | string or none | secret |  | bootstrap | The token every node's `[settings] token` must be to fetch its settings, secrets included. Unset, this admin delivers none (the internal routes answer 404). `FCP_ADMIN_SETTINGS_NODE_TOKEN` wins over the file. |

### `[sip]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `sip.realm` | string or none |  | platform | restart (not yet live): the realm is resolved at startup, then followed in the call managers' settings when this is unset | The SIP realm digest hashes are made in: what the registrars' and call managers' `[registrar] realm` and the presence server's `[sip] realm` say. Each binary reads its own copy today, and this one is the realm the stored hashes are made in, again on a change; they must agree. Unset, the call managers' realm from the store, else `fcp.local`. At a site (`api.managed_by`) the users carry the cloud's hashes, which are left alone. |

### `[storage]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `storage.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL; `FCP_ADMIN_DATABASE_URL` wins. |
| `storage.max_connections` | integer | `50` | node | restart (pool): the pool is sized when it is made | Connections to PostgreSQL the node may hold. Default: 50. |
| `storage.max_replica_lag_secs` | integer | `5` | service | restart (not yet live): the replica's health is watched with it from startup | Replication lag (seconds) beyond which reads return to the primary; also the read-after-write window. Default: 5. |
| `storage.min_connections` | integer | `5` |  | never read: the pool keeps no minimum; only `max_connections` is passed to it | Minimum database connections. |
| `storage.read_replica_url` | string or none (url) | secret |  | bootstrap | Streaming read replica (hot standby) that configuration reads are served from while it is healthy; writes always go to `database_url`. See `docs/MULTI_REGION.md`. |

### `[tts]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `tts.auth_token` | string or none | secret | platform | restart (not yet live): the speech services are made at startup | The TTS server's bearer token; `FCP_ADMIN_TTS_AUTH_TOKEN` wins. |
| `tts.cache_dir` | string (path) | `/tmp/fcp/tts_cache` | node | restart (directory): the speech services are made at startup | Where synthesized prompt audio is cached. Default: `/tmp/fcp/tts_cache`. |
| `tts.engine` | string or none |  | service | restart (not yet live): the speech services are made at startup | A TTS engine run in this process (e.g. `kokoro`), when there is no `remote_url`. |
| `tts.python_path` | string or none (path) |  | node | restart (not yet live): the speech services are made at startup | The Python interpreter `engine` runs under (e.g. `.venv/bin/python3`); unset, the engine's default. |
| `tts.remote_url` | string or none (url) |  | platform | restart (not yet live): the speech services are made at startup | The shared TTS server (`fcp-tts-server`, e.g. `http://127.0.0.1:8093`): prompts are spoken and previewed there, in the voices calls hear, and tenants' recognition previews heard. Wins over `engine`. |
| `tts.voice` | string or none |  | service | restart (not yet live): the speech services are made at startup | The voice prompts are spoken in when none is asked for; unset, the engine's default. |

### Top level

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `voicemail_greetings_dir` | string or none (path) |  | node | restart (directory): the directory is handed to the API, the retention sweep and the disk measure at startup | Where voicemail greetings are uploaded to and served from: the directory the voicemail server and call managers read (`docs/VOICEMAIL.md`). Unset, `/tmp/fcp/voicemail/greetings`. Also swept for orphan files under `[retention]`. |
| `voicemail_recordings_dir` | string or none (path) |  | node | restart (directory): the directory is handed to the API, the retention sweep and the disk measure at startup | Where voicemail messages' audio is read from for playback. Unset, `/tmp/fcp/voicemail/recordings`. |

### `[webhooks]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `webhooks.allow_private_targets` | boolean | `false` | platform | restart (not yet live): the webhook sender is made at startup | Let a tenant's webhook URL be a loopback, private or link-local address, for its tests and replays here: for a lab, never a deployment tenants use. Off by default. The events server's `[webhook] allow_private_targets` decides the same for deliveries; set both alike. |
| `webhooks.request_timeout_secs` | integer | `10` | platform | restart (not yet live): the webhook sender is made at startup | Seconds a test delivery or replay may take. Default: 10. |

## events


### `[auth]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `auth.previous_session_signing_keys` | list of string | secret | platform | live | The admin's `[api.session] previous_signing_keys`: tokens they signed are still accepted. In the settings store that one platform secret, `api.session.previous_signing_keys`; in a file, the same as the admin's. |
| `auth.session_signing_key` | string or none | secret | platform | live | The admin's `[api.session] signing_key`, so a signed-in browser's access token is accepted here too (`docs/IDENTITY_AND_DEVICES.md` phase 1). In the settings store it is that one sealed platform secret, `api.session.signing_key` (`docs/CONFIGURATION_IN_DATABASE.md` §2.10); in a file it must say the same. Unset, the key is derived from `token`, which works while the admin derives its key from the same token. |
| `auth.token` | string or none | secret | platform | live | The bearer token for ingest, queries and WebSocket clients (also `?token=` on the WebSocket); the admin's and every node's `[events] auth_token` is this. Required for a non-loopback bind. |

### `[cluster]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `cluster.enabled` | boolean | `false` | service | restart (not yet live): membership is joined at startup | Join cluster membership, so the admin and peers see this node. Off by default; the service beacon is written either way. |
| `cluster.heartbeat_interval_secs` | integer | `5` | service | restart (not yet live): membership is joined at startup with it | Seconds between this node's membership heartbeats. Default: 5. |
| `cluster.heartbeat_ttl_secs` | integer | `15` | service | restart (not yet live): membership is joined at startup with it | Seconds a heartbeat stays valid: a node silent for longer is taken to be gone. Default: 15; keep it a few heartbeats long. |
| `cluster.redis_url` | string or none (url) | secret |  | bootstrap | The Redis membership heartbeats into and the service beacon is written to. Unset, `event_bus.redis_url`; with neither, the node is not listed. |
| `cluster.region` | string or none |  | node | restart (not yet live): membership is joined at startup with it, and the beacon names it | Deployment region this node advertises in cluster membership, e.g. `us-east`; falls back to the `FCP_REGION` environment variable. Placement prefers nodes in the caller's region. See `docs/MULTI_REGION.md`. |

### `[event_bus]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `event_bus.buffer_size` | integer | `1000` |  | never read: the in-memory bus is made without a size | Buffer size for event streams. |
| `event_bus.bus_type` | string | `in-memory` | service | restart (not yet live): the event bus is built at startup | `in-memory` (the default: only what this server is posted) or `redis`: the cluster's event stream, read under `consumer_group`, with `/ingest` written to it. |
| `event_bus.claim_idle_secs` | integer | `60` | service | restart (not yet live): the stream consumer is started at startup with it | Seconds an event handed to a consumer may go unacknowledged before another takes it over, or this server when it starts again: the consumer that had it has gone (`docs/DEEP_TESTING.md` D5b). Default: 60. |
| `event_bus.consumer_group` | string | `fcp-events-server` | service | restart (not yet live): the event stream is opened at startup | The consumer group the events servers read the stream in: each event is taken by one server of the group. Default: `fcp-events-server`. |
| `event_bus.consumer_name` | string or none |  | node | restart (not yet live): the event stream is opened at startup | This server's consumer within the group, unique per instance; the node id when unset. It names one instance, so it is read from the file only and never stored with the section: a value stored once would be every server's sharing the database, and a default made at each start rewrote the section at each start (#341). A node's own key (`fcp_core::config_store::is_node_key`). |

### `[event_bus.peer_regions[]]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `event_bus.peer_regions[].key_prefix` | string or none |  | node | restart (store): the event bridge is started at startup | The key prefix the peer's nodes use; unset, this server's `redis_key_prefix`. |
| `event_bus.peer_regions[].redis_url` | string (url) | secret | node | restart (not yet live): the event bridge is started at startup | The peer region's Redis. |
| `event_bus.peer_regions[].region` | string |  | node | restart (not yet live): the event bridge is started at startup | The peer's `[cluster] region` label. |

### `[event_bus]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `event_bus.redis_key_prefix` | string | `fcp:` | platform | restart (store): the event stream is opened at startup | The nodes' Redis key prefix; the stream is `<prefix>event_stream`. Default: `fcp:`, which the call managers' prefix is: another loses their events. |
| `event_bus.redis_url` | string or none (url) | secret |  | bootstrap | The cluster's Redis, the event stream's; needed with `bus_type = "redis"`. |

### `[limits]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `limits.max_connections` | integer | `10000` | service | live | WebSocket connections this node holds at most. Default: 10000. |
| `limits.max_connections_per_tenant` | integer | `100` | service | live | WebSocket connections one tenant may hold on this node. Default: 100. |

### `[logging]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `logging.format` | string | `json` |  | bootstrap | Log format: `json`, `pretty` or `compact`. |
| `logging.level` | string | `info` |  | bootstrap | Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter. |

### `[notifications]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `notifications.base_retry_delay_secs` | integer | `30` | platform | restart (not yet live): the notifier is made at startup with it | Seconds before the second attempt; it doubles from there. Default: 30. |

### `[notifications.call]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `notifications.call.auth_token` | string or none | secret | platform | restart (not yet live): the notifier's channels are made at startup | That call manager's `[http] api_token`, sealed (`enc:v1:…`) or plain; `FCP_EVENTS_NOTIFY_CALL_TOKEN` wins. |
| `notifications.call.call_manager_url` | string (url) |  | platform | restart (not yet live): the notifier's channels are made at startup | A call manager's HTTP API (`http://fcp-call-manager:8080`), asked to ring each contact's extension and speak the notice. |
| `notifications.call.from` | string or none |  | platform | restart (not yet live): the notifier's channels are made at startup | Who the call comes from, a SIP URI; unset, the call manager's own. |
| `notifications.call.repeat` | integer | `2` | platform | restart (not yet live): the notifier's channels are made at startup | Times the notice is spoken once the call is answered. Default: 2. |
| `notifications.call.ring_timeout_secs` | integer | `30` | platform | restart (not yet live): the notifier's channels are made at startup | Seconds a contact's phone rings. Default: 30. |

### `[notifications]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `notifications.enabled` | boolean | `true` | service | restart (not yet live): the notifier is started, or not, at startup | Deliver emergency notifications from this server. On by default; it runs only with a channel (`smtp`, `sms`, `call`, or webhooks on) and the database. |
| `notifications.give_up_after_secs` | integer | `1800` | platform | restart (not yet live): the notifier is made at startup with it | Seconds after the call was placed past which nothing is retried: a notice an hour late tells nobody anything useful. Default: 1800. |
| `notifications.max_attempts` | integer | `5` | platform | restart (not yet live): the notifier is made at startup with it | Attempts per contact, the first included. Default: 5. |
| `notifications.max_retry_delay_secs` | integer | `300` | platform | restart (not yet live): the notifier is made at startup with it | The longest a delay grows to, in seconds. Default: 300. |
| `notifications.retry_interval_secs` | integer | `20` | service | restart (not yet live): the notifier's retries are started at startup with it | Seconds between looks for due retries. Default: 20. |

### `[notifications.sms]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `notifications.sms.from` | string or none |  | platform | restart (not yet live): the notifier's channels are made at startup | The number texts come from, when the provider wants one. |
| `notifications.sms.timeout_secs` | integer | `10` | platform | restart (not yet live): the notifier's channels are made at startup | Seconds a post may take. Default: 10. |
| `notifications.sms.token` | string or none | secret | platform | restart (not yet live): the notifier's channels are made at startup | The provider's bearer token, sealed (`enc:v1:…`) or plain. |
| `notifications.sms.url` | string (url) |  | platform | restart (not yet live): the notifier's channels are made at startup | Where the text is posted. |

### `[notifications.smtp]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `notifications.smtp.encryption` | string | `starttls` | platform | restart (not yet live): the notifier's channels are made at startup | `starttls` (the default), `tls`, or `none`. |
| `notifications.smtp.from` | string |  | platform | restart (not yet live): the notifier's channels are made at startup | The address notices come from. |
| `notifications.smtp.host` | string |  | platform | restart (not yet live): the notifier's channels are made at startup | The mail relay's host name. |
| `notifications.smtp.password` | string or none | secret | platform | restart (not yet live): the notifier's channels are made at startup | The relay's password. May be sealed with encryption at rest (`enc:v1:…`). |
| `notifications.smtp.port` | integer | `587` | platform | restart (not yet live): the notifier's channels are made at startup | Its port. Default: 587. |
| `notifications.smtp.timeout_secs` | integer | `20` | platform | restart (not yet live): the notifier's channels are made at startup | Seconds a send may take. Default: 20. |
| `notifications.smtp.username` | string or none |  | platform | restart (not yet live): the notifier's channels are made at startup | The relay's user name; unset, mail is sent without signing in. |

### `[service]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `service.node_id` | string | `events-<random UUID>` |  | bootstrap | This node's id: its row on the Services page, its layer in the store, and its consumer on the event stream unless `event_bus.consumer_name` says another. |
| `service.service_type` | string | `events` |  | bootstrap | The kind of service this node is in cluster membership, `events`: leave it unset. |

### `[settings]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `settings.admin_url` | string or none (url) |  |  | bootstrap | The admin this node fetches its settings from (`http://admin:8080`). Unset, the node runs on its file alone and the store is not read. |
| `settings.cache_file` | string or none (path) |  |  | bootstrap | Where the node keeps the settings it last applied, to start on when the admin cannot be reached (mode 600; it holds the secrets the node needs). Unset, `<node id>.settings.json` beside the node's configuration file, else in the working directory. |
| `settings.import_file` | string or none (path) |  |  | bootstrap | A file of this service's settings imported with the node's own at its first start: the settings a deployment ships (the compose stack's), so the node's file holds only its bootstrap. Read for that import alone, so nothing in it is drift; the node's own file wins where both set a key. A relative path is beside the node's file. |
| `settings.token` | string or none | secret |  | bootstrap | The token the admin asks of a node fetching its settings: the admin's `[settings] node_token`. |

### `[upstream]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `upstream.call_manager_url` | string | `http://localhost:8084` |  | never read: nothing here asks a call manager: registrations and calls are kept from the events this server receives | Call manager URL for registration data. |

### `[voicemail_email]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `voicemail_email.admin_url` | string or none |  | platform | restart (not yet live): the voicemail mailer is made at startup with it | The admin, whose internal route serves a message's audio to this server's `[auth] token`. Unset, the audio is read from the path the message names, which needs the voicemail volume mounted here. |
| `voicemail_email.enabled` | boolean | `true` | service | restart (not yet live): the voicemail mailer is started, or not, at startup | Email voicemail from this server to the mailboxes that ask for it. On by default; it runs only where this server opens its database (`webhook.database_url`, with webhooks or notifications on). |
| `voicemail_email.interval_secs` | integer | `2` | service | restart (not yet live): the voicemail mailer is started at startup with it | Seconds between looks for the emails that are due. Default: 2. |
| `voicemail_email.public_url` | string or none |  | platform | restart (not yet live): the voicemail mailer is made at startup with it | Where people reach the admin (`https://pbx.example.com`): the email links to the user's voicemail page and shows the tenant's logo from it. The platform's public URL: in the settings store the admin's `api.sso.public_url`, one setting (`docs/CONFIGURATION_IN_DATABASE.md` §2.10). Unset, the email has no links. |
| `voicemail_email.transcription_wait_secs` | integer | `60` | platform | restart (not yet live): the voicemail mailer is made at startup with it | Seconds an email waits for its message's transcription before it goes without one. Default: 60. |

### `[webhook]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `webhook.allow_private_targets` | boolean | `false` | platform | restart (not yet live): the webhook dispatcher is made at startup with it | Deliver to loopback, private and link-local addresses too: for a lab, never a deployment tenants use. Off by default. The admin's `[webhooks] allow_private_targets` decides the same for the URLs a tenant may save, its tests and replays; set both alike. |
| `webhook.base_retry_delay_secs` | integer | `30` | platform | restart (not yet live): the webhook dispatcher is made at startup with it | Seconds before a failed delivery's first retry, doubled each time. Default: 30. |
| `webhook.database_url` | string (url) | secret |  | bootstrap | The platform's PostgreSQL, opened when webhooks or notifications are on: the webhooks, notification contacts, mail relays and voicemail are read there; `FCP_EVENTS_WEBHOOK_DATABASE_URL` wins. |
| `webhook.enabled` | boolean | `false` | service | restart (not yet live): the webhook dispatcher is started, or not, at startup | Deliver tenants' webhooks from this server. Off by default. On, `database_url` must open, or the server refuses to start. |
| `webhook.max_concurrent` | integer | `50` | service | restart (not yet live): the webhook dispatcher is made at startup with it | Deliveries this node makes at once. Default: 50. |
| `webhook.max_retries` | integer | `5` | platform | restart (not yet live): the webhook dispatcher is made at startup with it | Times a failed delivery is tried again. Default: 5. |
| `webhook.max_retry_delay_secs` | integer | `3600` | platform | restart (not yet live): the webhook dispatcher is made at startup with it | The longest wait between retries, in seconds. Default: 3600. |
| `webhook.request_timeout_secs` | integer | `10` | platform | restart (not yet live): the webhook dispatcher is made at startup with it | Seconds a delivery may take. Default: 10. The admin's `[webhooks] request_timeout_secs` is the same for its test deliveries and replays. |
| `webhook.retry_interval_secs` | integer | `60` | service | restart (not yet live): the webhook dispatcher is made at startup with it | Seconds between looks for due retries. Default: 60. |

### `[websocket]`

| key | type | default | scope | applied | description |
|---|---|---|---|---|---|
| `websocket.batch_size` | integer | `10` | service | live | Events sent to a client in one message at most. Default: 10. |
| `websocket.batch_timeout` | integer | `100` | service | live | Milliseconds a batch waits to fill before it is sent. Default: 100. |
| `websocket.bind_address` | string (address) | `127.0.0.1:8081` | node | restart (not yet live): the socket is bound at startup | Where the HTTP API and WebSockets listen. Loopback by default (`127.0.0.1:8081`); a non-loopback bind needs `auth.token`. |
| `websocket.client_timeout` | integer | `60` | service | restart (not yet live): the connection manager is made at startup with it | Seconds a WebSocket client may be silent before it is dropped. Default: 60. |
| `websocket.heartbeat_interval` | integer | `30` | service | restart (not yet live): the connection manager is made at startup with it | Seconds between pings to each WebSocket client. Default: 30. |
| `websocket.max_message_size` | integer | `1048576` |  | never read: nothing passes it to the WebSocket; messages are not limited by it | Max message size (bytes). |
