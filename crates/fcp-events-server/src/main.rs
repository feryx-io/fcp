//! FCP Events Server - WebSocket event streaming service
//!
//! This service provides real-time event streaming to clients via WebSocket connections.
//! It subscribes to the FCP event bus and broadcasts events to connected clients based on
//! their subscriptions and tenant isolation.
//!
//! Additionally, it aggregates call state from multiple fcp-call-manager nodes and provides
//! REST endpoints for querying active calls and node status.

mod cli;
mod config;
mod connection;
mod nodes;
#[cfg(feature = "redis-events")]
mod snmp;
mod state;
mod storage;

use anyhow::{Context, Result};
use axum::{
    extract::{ws::WebSocketUpgrade, Path, Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use clap::Parser;
use fcp_core::storage::{ApiTokenStore, CredentialStore};
use fcp_core::TenantId;
use fcp_events::{
    CallEvent, EventPublisher, EventSubscriber, InMemoryEventBus, PlatformEvent, SystemEvent,
};
use fcp_webhooks::{WebhookDispatcher, WebhookDispatcherConfig};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing::{debug, error, info, warn};

use crate::cli::Cli;
use crate::config::EventsConfig;
use crate::connection::{cleanup_task, handle_websocket, ConnectionManager};
use crate::nodes::{NodeRegistry, NodeType};
use crate::state::{CallStateStore, RegistrationStateStore};

/// Application state shared across handlers
#[derive(Clone)]
struct AppState {
    /// The configuration, read per use: what the server holds is told of a
    /// live change by `apply_live` (`docs/CONFIGURATION_IN_DATABASE.md` C8).
    config: fcp_settings::client::Settings<EventsConfig>,
    /// `[auth]`, made again when it changes (live).
    auth: Arc<std::sync::RwLock<Arc<EventsAuthState>>>,
    manager: Arc<ConnectionManager>,
    event_bus: Arc<InMemoryEventBus>,
    call_store: Arc<CallStateStore>,
    registration_store: Arc<RegistrationStateStore>,
    node_registry: Arc<NodeRegistry>,
    /// This server's region (`[cluster] region` / `FCP_REGION`), if any,
    /// as the settings say now (`docs/LIVE_SETTINGS.md` L5).
    local_region: fcp_core::live::Slot<Option<String>>,
    /// What delivers, made again as its settings change: the bridge and
    /// the stream `/ingest` writes to are read from it per request.
    delivery: Arc<Delivery>,
}

#[derive(Clone)]
struct EventsAuthState {
    expected_token: Option<String>,
    api_token_store: Option<Arc<dyn ApiTokenStore>>,
    credential_store: Option<Arc<dyn CredentialStore>>,
    session_keys: Option<fcp_core::session::SessionKeys>,
    login_sessions: Option<Arc<dyn fcp_core::session::LoginSessionStore>>,
}

impl AppState {
    /// How requests are authenticated now.
    fn auth(&self) -> Arc<EventsAuthState> {
        Arc::clone(&self.auth.read().unwrap_or_else(|e| e.into_inner()))
    }
}

impl EventsAuthState {
    /// The same stores, with `[auth]`'s token and session keys as `config`
    /// says now.
    fn with_config(&self, config: &config::AuthConfig) -> Self {
        let (expected_token, session_keys) = auth_keys(config);
        Self {
            expected_token,
            session_keys,
            ..self.clone()
        }
    }

    fn auth_enabled(&self) -> bool {
        self.expected_token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .is_some()
    }
}

#[derive(Clone, Debug)]
pub(crate) enum AuthPrincipal {
    StaticAdmin,
    ApiToken {
        tenant_id: TenantId,
        permissions: Vec<String>,
    },
    Session {
        _username: String,
        role: String,
        tenant_id: TenantId,
    },
}

impl AuthPrincipal {
    fn has_operator_access(&self) -> bool {
        match self {
            Self::StaticAdmin => true,
            Self::ApiToken { permissions, .. } => {
                permissions.iter().any(|p| p == "admin" || p == "*")
            }
            Self::Session { role, .. } => role != "end_user",
        }
    }

    pub(crate) fn tenant_scope(&self) -> Option<&TenantId> {
        match self {
            Self::StaticAdmin => None,
            Self::ApiToken { tenant_id, .. } | Self::Session { tenant_id, .. } => Some(tenant_id),
        }
    }
}

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    // Parse command-line arguments
    let cli = Cli::parse();

    // The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C8).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-events-server.toml"),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let (file_config, options) = fcp_settings::client::prepare::<EventsConfig>(
        "events",
        config_path,
        file_text.as_deref(),
        cli.check_config,
        |c| c.service.node_id.clone(),
        |c| c.settings.clone(),
        pins,
        cli.settings_admin_url.clone(),
        cli.settings_token.clone(),
    )?;
    if cli.check_config {
        return fcp_settings::client::check_config::<EventsConfig>(
            &options,
            config::validate_config,
        );
    }

    // Logging is bootstrap: the file's and the pins', before settings arrive.
    {
        let mut logging = file_config.logging.clone();
        if let Some(level) = cli.log_level.as_ref().filter(|l| !l.trim().is_empty()) {
            logging.level = level.clone();
        }
        if let Some(format) = cli.log_format.as_ref().filter(|f| !f.trim().is_empty()) {
            logging.format = format.clone();
        }
        init_logging(&logging.level, &logging.format)?;
    }

    // The SNMP engine's boots are kept beside the last-known-good file
    // (docs/SNMP.md §2.5).
    let snmp_state_dir = fcp_settings::client::cache_path(&options)
        .parent()
        .map(std::path::Path::to_path_buf)
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let settings = fcp_settings::client::SettingsClient::<EventsConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // What this process starts on. Live settings reach what holds them
    // through `settings` (`apply_live`); restart-only ones stay as they are
    // here until the next start.
    let mut config: EventsConfig = (*settings.current()).clone();
    // The call notifier's token: laid on `[notifications.call]` where there
    // is one, never making one (it would have no address), so not a pin.
    if let Some(v) = cli
        .notify_call_token
        .as_ref()
        .filter(|v| !v.trim().is_empty())
    {
        match config.notifications.call.as_mut() {
            Some(call) => call.auth_token = Some(v.clone()),
            None => warn!("FCP_EVENTS_NOTIFY_CALL_TOKEN is set but [notifications.call] is not; it is not used"),
        }
    }

    info!(
        service = "fcp-events-server",
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "Starting FCP Events Server"
    );

    // Whether this server delivers emergency notifications: it is asked
    // to, and it has somewhere to deliver to (`docs/E911_BLOCK_2.md` §8).
    let notifications_wanted = config.notifications.enabled
        && (config.notifications.has_channel() || config.webhook.enabled);

    // Initialize PostgreSQL storage for the config store, webhooks and the
    // emergency notifier, which all read `webhook.database_url`.
    let storage_result = if config.webhook.enabled || notifications_wanted {
        // Webhooks on and no store to read them from would be webhooks
        // silently off: refuse to start instead, as every database service
        // does (docs/DEVELOPER_SURFACE.md §3, phase 5).
        Some(
            storage::initialize_storage(&config.webhook.database_url)
                .await
                .context("webhooks or notifications are on, and their store cannot be opened")?,
        )
    } else {
        None
    };
    let auth = build_auth_state(&config, storage_result.as_ref());

    // Create event bus. Events that originated in this region go on
    // `event_bus` (WebSocket clients, webhooks, state). Events a bridge
    // brought in from another region go on `remote_event_bus`: WebSocket
    // clients and state see them, webhooks do not — each event's webhooks
    // fire once, in the region it happened in (`docs/MULTI_REGION.md`).
    let event_bus = Arc::new(InMemoryEventBus::new());
    let remote_event_bus = Arc::new(InMemoryEventBus::new());
    let local_region = fcp_core::live::Slot::new(fcp_core::region::resolve_region(
        config.cluster.region.as_deref(),
    ));

    // Membership, joined or left as `[cluster] enabled` says now
    // (`docs/LIVE_SETTINGS.md` L5): made whenever there is a Redis.
    let membership = settings.section(|c: &EventsConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            c.websocket.bind_address,
            None,
        )
    });
    // Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = config
        .cluster
        .redis_url
        .as_ref()
        .or(config.event_bus.redis_url.as_ref())
        .map(|url| {
            let mut beacon = fcp_cluster::ServiceBeacon::new(
                fcp_cluster::ServiceIdentity::new(&config.service.node_id, "events")
                    .region(local_region.get())
                    .member(config.cluster.enabled)
                    .http(config.websocket.bind_address),
            )
            .membership_now({
                let membership = membership.clone();
                move || (*membership.get()).clone()
            })
            // The store's version each tick, and what this node applied.
            .settings(settings.beacon());
            if let Some(storage) = &storage_result {
                beacon = beacon.check(fcp_cluster::Check::database(
                    storage.pg_storage.ping_check(),
                ));
            }
            beacon.start(fcp_storage_redis::RedisConfig {
                url: url.clone(),
                ..Default::default()
            })
        });

    // Initialize cluster membership (if configured)
    #[cfg(feature = "storage-redis")]
    #[cfg(feature = "storage-redis")]
    let _cluster_manager = {
        let redis_url = config
            .cluster
            .redis_url
            .as_ref()
            .or(config.event_bus.redis_url.as_ref());
        if let Some(url) = redis_url {
            match fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
                url: url.clone(),
                ..Default::default()
            })
            .await
            {
                Ok(redis) => {
                    let member = fcp_cluster::ClusterMember {
                        heartbeat: None,
                        node_id: config.service.node_id.clone(),
                        node_type: config.service.service_type.clone(),
                        http_address: config.websocket.bind_address,
                        sip_address: "0.0.0.0:0".parse().unwrap(),
                        sip_tls_address: None,
                        capabilities: vec!["events".to_string(), "websocket".to_string()],
                        active_calls: 0,
                        started_at: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        version: env!("CARGO_PKG_VERSION").to_string(),
                        public_url: None,
                        capacity: None,
                        draining: false,
                        region: fcp_cluster::resolve_region(config.cluster.region.as_deref()),
                        video_budget: Vec::new(),
                        registering_trunks: Vec::new(),
                        view: None,
                    };
                    let cm = fcp_cluster::ClusterManager::new(redis, member);
                    cm.reconfigure((*membership.get()).clone());
                    let _handle = cm.start();
                    fcp_settings::client::follow_membership(cm.clone(), membership.clone());
                    if config.cluster.enabled {
                        info!("Cluster membership started");
                    }
                    Some(cm)
                }
                Err(e) => {
                    warn!(error = %e, "Failed to connect to Redis; cluster disabled");
                    None
                }
            }
        } else {
            if config.cluster.enabled {
                warn!("cluster.enabled = true but no redis_url configured; cluster disabled");
            }
            None
        }
    };

    // Create connection manager
    let manager = Arc::new(ConnectionManager::new(
        config.websocket.heartbeat_interval,
        config.websocket.client_timeout,
        config.limits.max_connections,
        config.limits.max_connections_per_tenant,
    ));

    // Create call state store, registration store, and node registry
    let call_store = Arc::new(CallStateStore::new());
    let registration_store = Arc::new(RegistrationStateStore::new());
    let node_registry = Arc::new(NodeRegistry::new());

    // What delivers: the webhooks, the emergency notifier, voicemail by
    // email and the Redis stream with its bridge, made at the start and
    // made again when their settings change (`docs/LIVE_SETTINGS.md` L4).
    // This server's SNMP engine: its id from the node id, its boots counted
    // up once per start (docs/SNMP.md §2.5).
    // The one its own traps go from when its settings are delivered (N3).
    let snmp_engine = settings.snmp_engine().unwrap_or_else(|| {
        let id = fcp_snmp::engine_id_text(&config.service.node_id);
        match fcp_snmp::LocalEngine::start(id.clone(), &snmp_state_dir) {
            Ok(engine) => Arc::new(engine),
            Err(e) => {
                warn!(error = %e, "SNMP: the engine's boots cannot be kept; counting from 1");
                Arc::new(fcp_snmp::LocalEngine::ephemeral(id))
            }
        }
    });
    #[cfg(feature = "redis-events")]
    let snmp_counters = Arc::new(snmp::Counters::default());
    let delivery = Arc::new(Delivery {
        storage: tokio::sync::Mutex::new(storage_result.map(Arc::new)),
        snmp_engine,
        #[cfg(feature = "redis-events")]
        snmp_counters: Arc::clone(&snmp_counters),
        event_bus: event_bus.clone(),
        remote_event_bus: remote_event_bus.clone(),
        call_store: call_store.clone(),
        registration_store: registration_store.clone(),
        node_registry: node_registry.clone(),
        mailer_events: Arc::new(StreamOrLocal::new(event_bus.clone())),
        local_region: local_region.clone(),
        notify_call_token: cli
            .notify_call_token
            .clone()
            .filter(|v| !v.trim().is_empty()),
        deliverers: Deliverers::default(),
        #[cfg(feature = "redis-events")]
        ingest_bus: fcp_core::live::Slot::new(None),
        #[cfg(feature = "redis-events")]
        bridge: fcp_core::live::Slot::new(None),
        tasks: std::sync::Mutex::new(Vec::new()),
        remaking: tokio::sync::Mutex::new(()),
    });
    delivery.start(&config).await;
    delivery.follow(settings.subscribe());

    // Create application state
    let state = AppState {
        config: settings.section(|c: &EventsConfig| c.clone()),
        auth: Arc::new(std::sync::RwLock::new(Arc::new(auth))),
        manager: manager.clone(),
        event_bus: event_bus.clone(),
        call_store: call_store.clone(),
        registration_store: registration_store.clone(),
        node_registry: node_registry.clone(),
        local_region: local_region.clone(),
        delivery: Arc::clone(&delivery),
    };

    // Build router with new endpoints
    let protected_routes = Router::new()
        .route("/status", get(status_handler))
        .route("/ws/:tenant_id", get(websocket_handler))
        .route("/ingest", post(ingest_handler))
        .route("/ingest/batch", post(ingest_batch_handler))
        .route("/calls", get(list_calls_handler))
        .route("/calls/:call_id", get(get_call_handler))
        .route("/registrations", get(list_registrations_handler))
        .route("/nodes", get(list_nodes_handler))
        .route("/stats", get(stats_handler))
        .with_state(state.clone());

    // Webhooks are managed on the admin API, tenant by tenant
    // (docs/DEVELOPER_SURFACE.md §3, phase 5); this server delivers them.
    let protected_routes = protected_routes.route_layer(middleware::from_fn_with_state(
        state.clone(),
        require_api_token,
    ));

    // What the notifier has done, for Prometheus (§9). Scraped without a
    // token, like /health.
    let notifier = delivery.deliverers.notifier.clone();
    #[cfg(feature = "redis-events")]
    let snmp_metrics = Arc::clone(&snmp_counters);
    let app = Router::new()
        .route("/health", get(health_handler))
        .route(
            "/metrics",
            get({
                let bridge_state = state.clone();
                #[cfg(feature = "redis-events")]
                let snmp_metrics = Arc::clone(&snmp_metrics);
                move || {
                    let metrics = notifier.get().map(|n| n.metrics());
                    let state = bridge_state.clone();
                    #[cfg(feature = "redis-events")]
                    let snmp_metrics = Arc::clone(&snmp_metrics);
                    async move {
                        let mut body = match metrics {
                            Some(metrics) => metrics.prometheus(),
                            None => String::new(),
                        };
                        // What crosses to each peer region
                        // (docs/MULTI_REGION_FOLLOWUPS.md §2.4).
                        body.push_str(&bridge_prometheus(&state));
                        #[cfg(feature = "redis-events")]
                        body.push_str(&snmp_metrics.prometheus());
                        body
                    }
                }
            }),
        )
        .merge(protected_routes)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http());

    // Start background tasks
    let manager_clone = manager.clone();
    tokio::spawn(async move {
        cleanup_task(manager_clone).await;
    });

    let event_bus_clone = event_bus.clone();
    let remote_bus_clone = remote_event_bus.clone();
    let manager_clone = manager.clone();
    let call_store_broadcast = call_store.clone();
    tokio::spawn(async move {
        event_broadcast_task(
            event_bus_clone,
            remote_bus_clone,
            manager_clone,
            call_store_broadcast,
        )
        .await;
    });

    // Spawn stale cleanup task
    let call_store_cleanup = call_store.clone();
    let registration_store_cleanup = registration_store.clone();
    let node_registry_cleanup = node_registry.clone();
    tokio::spawn(async move {
        stale_cleanup_task(
            call_store_cleanup,
            registration_store_cleanup,
            node_registry_cleanup,
        )
        .await;
    });

    // Live settings (docs/CONFIGURATION_IN_DATABASE.md C8): what the
    // server holds is told when the admin changes it.
    tokio::spawn(apply_live(settings.subscribe(), state.clone()));

    // Start server
    let bind_addr = config.websocket.bind_address;
    info!(bind_address = %bind_addr, "Starting WebSocket server");

    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("Failed to bind to {}", bind_addr))?;

    info!(bind_address = %bind_addr, "WebSocket server listening");

    // The address followed (`docs/LIVE_SETTINGS.md` L5).
    let address = settings.section(|c: &EventsConfig| c.websocket.bind_address);
    let shutdown = fcp_settings::client::Shutdown::on(shutdown_signal());
    fcp_settings::client::serve_following(
        "websocket",
        listener,
        address,
        fcp_settings::client::REBIND_GRACE,
        move |listener, stop| {
            let (app, shutdown) = (app.clone(), shutdown.clone());
            async move {
                if let Err(e) = axum::serve(listener, app)
                    .with_graceful_shutdown(shutdown.or(stop))
                    .await
                {
                    tracing::error!(%e, "The HTTP listener failed");
                }
            }
        },
    )
    .await;

    // Shutdown cluster manager
    #[cfg(feature = "storage-redis")]
    if let Some(ref cm) = _cluster_manager {
        cm.shutdown().await;
    }
    #[cfg(feature = "storage-redis")]
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    info!("FCP Events Server shutdown complete");
    Ok(())
}

/// Initialize tracing/logging
fn init_logging(level: &str, format: &str) -> Result<()> {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    fcp_cluster::logging::init(level, format, true)
}

/// Take each live setting as the admin changes it: `[auth]` (the token
/// and session keys made again) and `[limits]`; the WebSocket's batching is
/// read per connection. Restart-only settings never reach here changed:
/// the client holds them as the server started.
async fn apply_live(
    mut settings: tokio::sync::watch::Receiver<Arc<EventsConfig>>,
    state: AppState,
) {
    let mut was = settings.borrow_and_update().clone();
    while settings.changed().await.is_ok() {
        let now = settings.borrow_and_update().clone();
        if !same(&was.auth, &now.auth) {
            let next = state.auth().with_config(&now.auth);
            *state.auth.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(next);
            info!("[auth] changed");
        }
        if !same(&was.limits, &now.limits) {
            state.manager.set_limits(
                now.limits.max_connections,
                now.limits.max_connections_per_tenant,
            );
            info!("[limits] changed");
        }
        if !same(&was.websocket, &now.websocket) {
            state.manager.set_timing(
                now.websocket.heartbeat_interval,
                now.websocket.client_timeout,
            );
            info!("[websocket] timing changed");
        }
        was = now;
    }
}

/// Whether two sections say the same.
fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// The command line's and environment's overrides (`FCP_EVENTS_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("auth.token", given(&cli.auth_token))
        .set("auth.session_signing_key", given(&cli.session_signing_key))
        .set("webhook.database_url", given(&cli.webhook_database_url))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    if let Some(bind) = given(&cli.bind_addr) {
        let addr: std::net::SocketAddr = bind.parse().context("Invalid bind address format")?;
        pins.set("websocket.bind_address", Some(addr));
    }
    Ok(pins)
}

/// `[auth]`'s token and the session keys made from it.
fn auth_keys(
    config: &config::AuthConfig,
) -> (Option<String>, Option<fcp_core::session::SessionKeys>) {
    let expected_token = config
        .token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(ToOwned::to_owned);
    let session_keys = fcp_core::session::SessionKeys::from_config(
        config
            .session_signing_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty()),
        &config.previous_session_signing_keys,
        expected_token.as_deref(),
    );
    (expected_token, session_keys)
}

fn build_auth_state(
    config: &EventsConfig,
    storage_result: Option<&storage::StorageResult>,
) -> EventsAuthState {
    let (expected_token, session_keys) = auth_keys(&config.auth);

    let api_token_store = storage_result.map(|storage| {
        Arc::new(fcp_storage_postgres::api_token::PostgresApiTokenStore::new(
            storage.pg_storage.pool().clone(),
        )) as Arc<dyn ApiTokenStore>
    });
    let credential_store =
        storage_result.map(|storage| storage.pg_storage.clone() as Arc<dyn CredentialStore>);
    let login_sessions = storage_result.map(|storage| {
        Arc::new(
            fcp_storage_postgres::login_session::PostgresLoginSessionStore::new(
                storage.pg_storage.pool().clone(),
            ),
        ) as Arc<dyn fcp_core::session::LoginSessionStore>
    });
    EventsAuthState {
        expected_token,
        api_token_store,
        credential_store,
        session_keys,
        login_sessions,
    }
}

fn extract_bearer_token(header_value: &str) -> Option<&str> {
    header_value
        .strip_prefix("Bearer ")
        .or_else(|| header_value.strip_prefix("bearer "))
        .map(str::trim)
}

fn extract_token_from_headers(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(extract_bearer_token)
        .map(ToOwned::to_owned)
}

fn extract_query_token(uri: &axum::http::Uri) -> Option<String> {
    let query = uri.query()?;

    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == "token")
        .map(|(_, value)| value.into_owned())
}

async fn authenticate_presented_token(
    auth: &EventsAuthState,
    token: &str,
) -> Option<AuthPrincipal> {
    if let Some(expected_token) = auth.expected_token.as_deref() {
        if fcp_core::secret::constant_time_eq(token, expected_token) {
            return Some(AuthPrincipal::StaticAdmin);
        }
    }

    if token.starts_with("fcp_") {
        if let Some(store) = auth.api_token_store.as_ref() {
            // Open, not revoked, and its maker still active
            // (docs/DEVELOPER_SURFACE.md §3, phase 1); a personal token
            // reaches only its maker's `/me` routes on the admin API.
            let users = auth.credential_store.as_deref();
            let fcp_core::AuthenticatedApiToken { token, .. } =
                fcp_core::authenticate_api_token(store.as_ref(), users, token).await?;
            if token.scope != fcp_core::ApiTokenScope::Admin {
                return None;
            }

            let store = Arc::clone(store);
            let token_id = token.id;
            tokio::spawn(async move {
                if let Err(error) = store.update_last_used(&token_id).await {
                    debug!(error = %error, "Failed to update API token last_used_at");
                }
            });

            return Some(AuthPrincipal::ApiToken {
                tenant_id: token.tenant_id,
                permissions: token.permissions,
            });
        }
    }

    validate_session_token(auth, token).await
}

async fn authenticate_request_token(
    auth: &EventsAuthState,
    headers: &axum::http::HeaderMap,
    uri: &axum::http::Uri,
) -> Option<AuthPrincipal> {
    let token = extract_token_from_headers(headers).or_else(|| extract_query_token(uri))?;
    authenticate_presented_token(auth, &token).await
}

async fn validate_session_token(auth: &EventsAuthState, token: &str) -> Option<AuthPrincipal> {
    let keys = auth.session_keys.as_ref()?;
    let now = std::time::SystemTime::now();
    // With the users to hand, the shared check: the session live, the user
    // active, the role as it is now (`docs/IDENTITY_AND_DEVICES.md` phase 1).
    if let Some(users) = auth.credential_store.as_ref() {
        let principal = fcp_core::session::authenticate_session(
            token,
            keys,
            users.as_ref(),
            auth.login_sessions.as_deref(),
            now,
        )
        .await?;
        let user = principal.user;
        // The most privileged of their own role and their groups'
        // (`docs/USERS.md` §5): operator access asks only whether any is
        // an administrator's.
        let role = fcp_core::UserRole::most_privileged(
            std::iter::once(user.role).chain(principal.group_roles),
        )
        .unwrap_or(user.role);
        return Some(AuthPrincipal::Session {
            _username: user.username,
            role: serde_json::to_value(role)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            tenant_id: user.tenant_id,
        });
    }
    // Without them, the token's own word, as before.
    let claims = keys.decode(token, now).ok()?;
    Some(AuthPrincipal::Session {
        _username: claims.username.unwrap_or(claims.sub),
        role: claims.role,
        tenant_id: claims.tenant_id.parse::<TenantId>().ok()?,
    })
}

async fn require_api_token(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    if !state.auth().auth_enabled() {
        request.extensions_mut().insert(AuthPrincipal::StaticAdmin);
        return next.run(request).await;
    }

    if let Some(principal) =
        authenticate_request_token(&state.auth(), request.headers(), request.uri()).await
    {
        if !principal.has_operator_access() {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error": "Operator access required"})),
            )
                .into_response();
        }

        request.extensions_mut().insert(principal);
        return next.run(request).await;
    }

    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({"error": "Invalid or missing authentication token"})),
    )
        .into_response()
}

/// Health check endpoint
async fn health_handler() -> impl IntoResponse {
    (StatusCode::OK, "OK")
}

/// Status endpoint with connection statistics
async fn status_handler(State(state): State<AppState>) -> impl IntoResponse {
    let config = state.config.get();
    let call_stats = state.call_store.get_stats();
    let node_stats = state.node_registry.get_stats();

    let status = serde_json::json!({
        "status": "operational",
        "service": "fcp-events-server",
        "version": env!("CARGO_PKG_VERSION"),
        "node_id": config.service.node_id,
        "connections": {
            "total": state.manager.connection_count(),
            "max": config.limits.max_connections,
        },
        "calls": {
            "active": call_stats.initiated + call_stats.ringing + call_stats.answered,
            "total_tracked": call_stats.total,
        },
        "nodes": {
            "total": node_stats.total,
            "healthy": node_stats.healthy,
        },
        "region": {
            "local": state.local_region.get(),
            "bridge": bridge_status(&state),
        },
        "config": {
            "heartbeat_interval_secs": config.websocket.heartbeat_interval.as_secs(),
            "client_timeout_secs": config.websocket.client_timeout.as_secs(),
            "batch_size": config.websocket.batch_size,
        }
    });

    Json(status)
}

/// The per-peer bridge counters for `/metrics`; empty without a bridge.
#[cfg(feature = "redis-events")]
fn bridge_prometheus(state: &AppState) -> String {
    let region = state
        .local_region
        .get()
        .unwrap_or_default()
        .replace('"', "");
    let labels = if region.is_empty() {
        String::new()
    } else {
        format!("region=\"{region}\"")
    };
    fcp_storage_redis::event_bus::peers_prometheus(&bridge_status(state), &labels)
}

#[cfg(not(feature = "redis-events"))]
fn bridge_prometheus(_state: &AppState) -> String {
    String::new()
}

/// Per-peer bridge status for `/status`; empty without a bridge.
#[cfg(feature = "redis-events")]
fn bridge_status(state: &AppState) -> Vec<fcp_storage_redis::event_bus::PeerBridgeStatus> {
    state
        .delivery
        .bridge
        .get()
        .map(|b| b.status())
        .unwrap_or_default()
}

#[cfg(not(feature = "redis-events"))]
fn bridge_status(_state: &AppState) -> Vec<serde_json::Value> {
    Vec::new()
}

/// WebSocket upgrade handler
async fn websocket_handler(
    ws: WebSocketUpgrade,
    Path(tenant_id_str): Path<String>,
    Query(query): Query<WebSocketAuthQuery>,
    headers: axum::http::HeaderMap,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let tenant_id = match tenant_id_str.parse::<TenantId>() {
        Ok(id) => id,
        Err(e) => {
            error!(tenant_id = %tenant_id_str, error = %e, "Invalid tenant ID");
            return (StatusCode::BAD_REQUEST, "Invalid tenant ID").into_response();
        }
    };

    let mut allow_all_tenants = false;
    if state.auth().auth_enabled() {
        let provided_token = extract_token_from_headers(&headers).or(query.token);
        match provided_token {
            Some(token) => {
                match authenticate_presented_token(&state.auth(), &token).await {
                    Some(principal) if principal.has_operator_access() => {
                        if let Some(scope) = principal.tenant_scope() {
                            if scope != &tenant_id {
                                return (
                                    StatusCode::FORBIDDEN,
                                    Json(serde_json::json!({"error": "Tenant scope mismatch"})),
                                )
                                    .into_response();
                            }
                        } else {
                            allow_all_tenants = true;
                        }
                    }
                    Some(_) => {
                        return (
                            StatusCode::FORBIDDEN,
                            Json(serde_json::json!({"error": "Operator access required"})),
                        )
                            .into_response();
                    }
                    None => {
                        return (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({"error": "Invalid or missing authentication token"})),
                    )
                        .into_response();
                    }
                }
            }
            None => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({"error": "Invalid or missing authentication token"})),
                )
                    .into_response();
            }
        }
    }

    info!(tenant_id = %tenant_id, "WebSocket upgrade request");

    // Create event channel for this connection: bounded, so a client that
    // stops reading is dropped rather than queued for without end.
    let (event_tx, event_rx) = mpsc::channel(connection::EVENTS_PER_CONNECTION);

    // Register connection
    let conn_id = match state
        .manager
        .register(tenant_id, allow_all_tenants, event_tx)
    {
        Ok(id) => id,
        Err(e) => {
            error!(tenant_id = %tenant_id, error = %e, "Failed to register connection");
            return (StatusCode::SERVICE_UNAVAILABLE, e).into_response();
        }
    };

    // Upgrade to WebSocket, batching and limiting messages as the settings
    // say now (live).
    let (batch_size, batch_timeout, max_message_size) = {
        let config = state.config.get();
        (
            config.websocket.batch_size,
            config.websocket.batch_timeout,
            config.websocket.max_message_size,
        )
    };
    ws.max_message_size(max_message_size)
        .max_frame_size(max_message_size)
        .on_upgrade(move |socket| {
            handle_websocket(
                socket,
                conn_id,
                tenant_id,
                state.manager,
                event_rx,
                batch_size,
                batch_timeout,
            )
        })
        .into_response()
}

#[derive(Debug, Deserialize)]
struct WebSocketAuthQuery {
    token: Option<String>,
}

/// The header a posting node names itself in. Without it an ingested
/// event is filed under `ingest`.
const NODE_ID_HEADER: &str = "x-node-id";

fn posting_node(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get(NODE_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Ingest events another service posted (a conference server, IVR,
/// voicemail server or the admin). With Redis as the bus they go on the
/// stream under the posting node's id, and this server sees them again
/// through its consumer like any other event — once, and so does every
/// other events server here and every peer region
/// (`docs/DEPLOYMENT_GAPS.md` §1.6). With the in-memory bus they reach
/// this process only. A stream that cannot be written is `503`, so the
/// poster's retry carries the event rather than this server dropping it.
async fn ingest_events(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    events: Vec<PlatformEvent>,
) -> StatusCode {
    #[cfg(feature = "redis-events")]
    if let Some(bus) = state.delivery.ingest_bus.get() {
        let node_id = posting_node(headers).unwrap_or_else(|| "ingest".to_string());
        // Events a site sent up its link name the site
        // (`docs/HYBRID_CONTROL_PLANE.md` §3.3) and fire here as this
        // region's own.
        let site = headers
            .get(fcp_events::ORIGIN_SITE_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return match bus
            .publish_many_from_site(&node_id, site.as_deref(), events)
            .await
        {
            Ok(()) => StatusCode::ACCEPTED,
            Err(e) => {
                warn!(error = %e, node_id = %node_id, "Ingested events could not be written to the stream");
                StatusCode::SERVICE_UNAVAILABLE
            }
        };
    }

    let node_id = posting_node(headers);
    for event in events {
        process_event_for_state(
            &event,
            &state.call_store,
            &state.registration_store,
            &state.node_registry,
            node_id.as_deref(),
        );
        let _ = state.event_bus.publish(event).await;
    }
    StatusCode::ACCEPTED
}

/// Ingest a single event from another service.
async fn ingest_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(event): Json<PlatformEvent>,
) -> impl IntoResponse {
    ingest_events(&state, &headers, vec![event]).await
}

/// Ingest a batch of events from another service.
async fn ingest_batch_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(events): Json<Vec<PlatformEvent>>,
) -> impl IntoResponse {
    ingest_events(&state, &headers, events).await
}

/// Query parameters for listing calls
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
struct ListCallsQuery {
    /// Filter by node ID
    node_id: Option<String>,
    /// Include ended calls (default: false)
    #[serde(default)]
    include_ended: bool,
}

/// List active calls endpoint
async fn list_calls_handler(
    State(state): State<AppState>,
    Query(query): Query<ListCallsQuery>,
) -> impl IntoResponse {
    let calls = if let Some(ref node_id) = query.node_id {
        state.call_store.get_active_calls_by_node(node_id)
    } else {
        state.call_store.get_active_calls()
    };

    Json(serde_json::json!({
        "calls": calls,
        "count": calls.len(),
    }))
}

/// Get a specific call by ID
async fn get_call_handler(
    State(state): State<AppState>,
    Path(call_id): Path<String>,
) -> impl IntoResponse {
    match state.call_store.get_call(&call_id) {
        Some(call) => Json(serde_json::json!({"call": call})).into_response(),
        None => (StatusCode::NOT_FOUND, "Call not found").into_response(),
    }
}

/// List all active registrations (aggregated from all call-manager nodes)
async fn list_registrations_handler(State(state): State<AppState>) -> impl IntoResponse {
    let registrations = state.registration_store.get_all_registrations();
    Json(serde_json::json!({
        "registrations": registrations,
        "count": registrations.len(),
    }))
}

/// List registered nodes endpoint
async fn list_nodes_handler(State(state): State<AppState>) -> impl IntoResponse {
    let nodes = state.node_registry.get_all_nodes();
    Json(serde_json::json!({
        "nodes": nodes,
        "count": nodes.len(),
    }))
}

/// Aggregated statistics endpoint
async fn stats_handler(State(state): State<AppState>) -> impl IntoResponse {
    let call_stats = state.call_store.get_stats();
    let node_stats = state.node_registry.get_stats();

    Json(serde_json::json!({
        "calls": {
            "total": call_stats.total,
            "active": call_stats.initiated + call_stats.ringing + call_stats.answered,
            "by_state": {
                "initiated": call_stats.initiated,
                "ringing": call_stats.ringing,
                "answered": call_stats.answered,
                "ended": call_stats.ended,
                "failed": call_stats.failed,
            }
        },
        "nodes": {
            "total": node_stats.total,
            "healthy": node_stats.healthy,
            "degraded": node_stats.degraded,
            "offline": node_stats.offline,
            "total_calls": node_stats.total_calls,
        },
        "websocket_connections": state.manager.connection_count(),
    }))
}

/// Process an event for state tracking (call store, registration store, and node registry).
fn process_event_for_state(
    event: &PlatformEvent,
    call_store: &CallStateStore,
    registration_store: &RegistrationStateStore,
    node_registry: &NodeRegistry,
    source_node_id: Option<&str>,
) {
    match event {
        PlatformEvent::Call(call_event) => {
            // Extract node_id and update node registry
            let node_id = extract_node_id_from_call_event(call_event);
            if let Some(ref node_id) = node_id {
                node_registry.register_or_update(node_id, Some(NodeType::CallManager));
            }

            // Update call counts based on event type
            match call_event {
                CallEvent::Initiated {
                    node_id: Some(ref nid),
                    ..
                } => {
                    node_registry.increment_calls(nid);
                }
                CallEvent::Ended {
                    node_id: Some(ref nid),
                    ..
                }
                | CallEvent::Failed {
                    node_id: Some(ref nid),
                    ..
                } => {
                    node_registry.decrement_calls(nid);
                }
                _ => {}
            }

            // Process event in call store
            call_store.process_event(call_event);
        }
        PlatformEvent::Registration(reg_event) => {
            // Process registration event
            registration_store.process_event(reg_event, source_node_id);
            debug!(event = ?reg_event, "Processed registration event");
        }
        PlatformEvent::System(system_event) => {
            match system_event {
                SystemEvent::Started { node_id, .. } => {
                    info!(node_id = %node_id, "Node registered via SystemEvent::Started");
                    node_registry.register_or_update(node_id, Some(NodeType::CallManager));
                }
                SystemEvent::Stopping { node_id, .. } => {
                    info!(node_id = %node_id, "Node stopping");
                    // Node will be marked offline via stale check
                }
                SystemEvent::HealthCheck {
                    node_id, healthy, ..
                } => {
                    debug!(node_id = %node_id, healthy = %healthy, "Health check received");
                    if *healthy {
                        node_registry.register_or_update(node_id, Some(NodeType::CallManager));
                    }
                }
                SystemEvent::ConfigChanged { .. } => {
                    // Config changes are handled by call-manager nodes via cache invalidation
                }
                SystemEvent::DeviceFirmwareBehind { .. }
                | SystemEvent::DevicePushFailed { .. }
                | SystemEvent::EmailFailed { .. }
                | SystemEvent::BackupCompleted { .. }
                | SystemEvent::BackupFailed { .. }
                | SystemEvent::BackupOverdue { .. }
                | SystemEvent::StorageLow { .. }
                | SystemEvent::StorageRecovered { .. }
                | SystemEvent::KekUnreachable { .. }
                | SystemEvent::KekRecovered { .. }
                | SystemEvent::CheckFailed { .. }
                | SystemEvent::CheckRecovered { .. }
                | SystemEvent::ProcessResourceHigh { .. }
                | SystemEvent::ProcessResourceNormal { .. }
                | SystemEvent::CertificateExpiring { .. }
                | SystemEvent::CertificateRenewed { .. }
                | SystemEvent::LoadHigh { .. }
                | SystemEvent::LoadNormal { .. }
                | SystemEvent::RegistrationsDropped { .. }
                | SystemEvent::RegistrationsRecovered { .. }
                | SystemEvent::TrunkFailuresHigh { .. }
                | SystemEvent::TrunkFailuresNormal { .. }
                | SystemEvent::RedisMemoryHigh { .. }
                | SystemEvent::RedisMemoryNormal { .. }
                | SystemEvent::SipSourceBlocked { .. }
                | SystemEvent::SipSourceDenied { .. }
                | SystemEvent::SettingsChanged { .. }
                | SystemEvent::RestartPending { .. }
                | SystemEvent::RestartCompleted { .. } => {
                    // Delivered to the tenant's webhooks and live views.
                }
                SystemEvent::NodeJoined { node_id, .. } => {
                    info!(node_id = %node_id, "Node joined cluster");
                    node_registry.register_or_update(node_id, Some(NodeType::CallManager));
                }
                SystemEvent::NodeLeft { node_id, .. } => {
                    info!(node_id = %node_id, "Node left cluster");
                }
                SystemEvent::NodeDraining {
                    node_id,
                    calls,
                    wait_secs,
                    ..
                } => {
                    info!(
                        node_id = %node_id,
                        calls = %calls,
                        wait_secs = %wait_secs,
                        "Node draining"
                    );
                }
                SystemEvent::NodeDrained {
                    node_id,
                    calls_ended,
                    waited_secs,
                    ..
                } => {
                    info!(
                        node_id = %node_id,
                        calls_ended = %calls_ended,
                        waited_secs = %waited_secs,
                        "Node drained"
                    );
                }
                SystemEvent::ClusterViewChanged {
                    node_id,
                    state,
                    summary,
                    ..
                } => {
                    // Said, not acted on (docs/MULTI_REGION_FOLLOWUPS.md §2.3).
                    info!(node_id = %node_id, state = %state, "Node's cluster view changed: {summary}");
                }
                SystemEvent::VersionSkew {
                    node_id,
                    skew,
                    summary,
                    ..
                } => {
                    // Said, not acted on (docs/BACKUP_AND_RESTORE.md §5).
                    info!(node_id = %node_id, skew = %skew, "Cluster releases changed: {summary}");
                }
                SystemEvent::SiteLinkChanged {
                    site_id, name, up, ..
                } => {
                    info!(site_id = %site_id, name = %name, up = %up, "A site's link changed");
                }
                SystemEvent::ServiceUp {
                    service_id, kind, ..
                } => {
                    info!(service_id = %service_id, kind = %kind, "A service came up");
                }
                SystemEvent::ServiceDown {
                    service_id,
                    kind,
                    stopped,
                    ..
                } => {
                    info!(service_id = %service_id, kind = %kind, stopped = %stopped, "A service went down");
                }
            }
        }
        _ => {
            // Other events don't affect state tracking
        }
    }
}

/// Publishes on the Redis stream once it is there (every consumer hears it,
/// this server's webhooks included), else on this server's own bus.
struct StreamOrLocal {
    stream: fcp_core::live::Slot<Option<Arc<dyn EventPublisher>>>,
    local: Arc<InMemoryEventBus>,
}

impl StreamOrLocal {
    fn new(local: Arc<InMemoryEventBus>) -> Self {
        Self {
            stream: fcp_core::live::Slot::new(None),
            local,
        }
    }

    /// The stream from now on, or none (the bus made again, L4).
    fn set_stream(&self, stream: Option<Arc<dyn EventPublisher>>) {
        self.stream.set(stream);
    }
}

#[async_trait::async_trait]
impl EventPublisher for StreamOrLocal {
    async fn publish(&self, event: fcp_events::PlatformEvent) -> anyhow::Result<()> {
        match self.stream.get() {
            Some(stream) => stream.publish(event).await,
            None => self.local.publish(event).await,
        }
    }
}

/// Where mail goes out: the tenant's relay, else the platform's, both kept
/// in the database and read at each message; the file's
/// `[notifications.smtp]` is the relay where the database has none
/// (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.5).
async fn build_relays(
    config: &config::NotificationsConfig,
    storage: &storage::StorageResult,
) -> anyhow::Result<fcp_notify::relay::Relays> {
    use fcp_core::encryption::EncryptionStore;
    let password = match config
        .smtp
        .as_ref()
        .and_then(|s| s.password.clone())
        .filter(|v| !v.is_empty())
    {
        Some(value) if value.starts_with("enc:") => Some(
            storage
                .pg_storage
                .open_secret(&value)
                .await
                .context("Failed to open a sealed notifications credential")?,
        ),
        other => other,
    };
    let (fallback, timeout) = match &config.smtp {
        Some(smtp) => {
            let settings = fcp_notify::email::SmtpSettings {
                host: smtp.host.clone(),
                port: smtp.port,
                encryption: smtp.encryption.clone(),
                username: smtp.username.clone(),
                password,
                from: smtp.from.clone(),
                timeout: Duration::from_secs(smtp.timeout_secs.max(1)),
            };
            (Some(settings.relay()?), settings.timeout)
        }
        None => (None, Duration::from_secs(30)),
    };
    Ok(fcp_notify::relay::Relays::new(
        Some(Arc::clone(&storage.pg_storage) as Arc<dyn fcp_core::email_relay::EmailRelayStore>),
        fallback,
        timeout,
    ))
}

/// Voicemail by email (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6): the mailer
/// queueing a message's email when it is recorded and sending what is due.
async fn build_mailer(
    config: &config::EventsConfig,
    storage: &storage::StorageResult,
    events: Arc<dyn EventPublisher>,
) -> anyhow::Result<fcp_notify::voicemail::VoicemailMailer> {
    let vm = &config.voicemail_email;
    let audio = match vm
        .admin_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(url) => fcp_notify::voicemail::AudioSource::admin(url, config.auth.token.clone())?,
        None => fcp_notify::voicemail::AudioSource::Local,
    };
    let pg = &storage.pg_storage;
    let stores = fcp_notify::voicemail::MailerStores {
        deliveries: Arc::clone(pg) as Arc<dyn fcp_core::email_delivery::EmailDeliveryStore>,
        voicemail: Arc::clone(pg) as Arc<dyn fcp_core::storage::VoicemailStore>,
        users: Arc::clone(pg) as Arc<dyn fcp_core::storage::CredentialStore>,
        tenants: Arc::clone(pg) as Arc<dyn fcp_core::storage::TenantStore>,
        brands: Some(Arc::clone(pg) as Arc<dyn fcp_core::branding::BrandStore>),
    };
    let settings = fcp_notify::voicemail::MailerSettings {
        public_url: vm.public_url.clone().filter(|u| !u.trim().is_empty()),
        transcription_wait: Duration::from_secs(vm.transcription_wait_secs),
        ..Default::default()
    };
    Ok(fcp_notify::voicemail::VoicemailMailer::new(
        build_relays(&config.notifications, storage).await?,
        stores,
        audio,
        settings,
    )
    .with_events(events))
}

/// The notifier this deployment delivers with: the channels its
/// configuration gives it, and the retry policy it was given
/// (`docs/E911_BLOCK_2.md` §8.3). Credentials sealed with encryption at
/// rest are opened here.
async fn build_notifier(
    config: &config::NotificationsConfig,
    storage: &storage::StorageResult,
    events: Arc<dyn fcp_events::EventBus>,
    webhooks: Option<Arc<fcp_webhooks::dispatcher::WebhookDispatcher>>,
) -> anyhow::Result<fcp_notify::EmergencyNotifier> {
    use fcp_core::encryption::EncryptionStore;

    let store: Arc<dyn fcp_core::e911::EmergencyStore> = Arc::new(
        fcp_storage_postgres::emergency::PostgresEmergencyStore::new(
            storage.pg_storage.pool().clone(),
        ),
    );
    let open = |value: Option<String>| {
        let storage = Arc::clone(&storage.pg_storage);
        async move {
            match value.filter(|v| !v.is_empty()) {
                Some(value) if value.starts_with("enc:") => storage
                    .open_secret(&value)
                    .await
                    .map(Some)
                    .context("Failed to open a sealed notifications credential"),
                other => Ok(other),
            }
        }
    };

    let policy = fcp_notify::RetryPolicy {
        max_attempts: config.max_attempts.max(1),
        base_delay: Duration::from_secs(config.base_retry_delay_secs.max(1)),
        max_delay: Duration::from_secs(config.max_retry_delay_secs.max(1)),
        give_up_after: Duration::from_secs(config.give_up_after_secs.max(1)),
    };
    let mut notifier = fcp_notify::EmergencyNotifier::new(store, policy)
        .with_events(events as Arc<dyn EventPublisher>);

    notifier = notifier.with_channel(Arc::new(fcp_notify::email::EmailChannel::with_relays(
        build_relays(config, storage).await?,
    )));
    if let Some(sms) = &config.sms {
        let settings = fcp_notify::sms::SmsSettings {
            url: sms.url.clone(),
            token: open(sms.token.clone()).await?,
            from: sms.from.clone(),
            timeout: Duration::from_secs(sms.timeout_secs.max(1)),
        };
        notifier = notifier.with_channel(Arc::new(fcp_notify::sms::SmsChannel::new(settings)?));
    }
    if let Some(call) = &config.call {
        let settings = fcp_notify::call::CallSettings {
            call_manager_url: call.call_manager_url.clone(),
            auth_token: open(call.auth_token.clone()).await?,
            from: call.from.clone(),
            ring_timeout: Duration::from_secs(call.ring_timeout_secs.max(1)),
            repeat: call.repeat.max(1),
            // The call rings, is answered and is spoken to, and a contact
            // who may listen in is asked whether to and waits for the call
            // to be answered, so it takes longer than the ringing alone.
            timeout: Duration::from_secs(call.ring_timeout_secs.max(1) + 150),
        };
        notifier = notifier.with_channel(Arc::new(fcp_notify::call::CallChannel::new(settings)?));
    }
    if let Some(dispatcher) = webhooks {
        notifier = notifier.with_channel(Arc::new(fcp_notify::webhook::WebhookChannel::new(
            dispatcher,
        )));
    }
    if notifier.kinds().is_empty() {
        anyhow::bail!(
            "notifications.enabled is true but no channel is configured: add [notifications.smtp],              [notifications.sms] or [notifications.call], or enable webhooks"
        );
    }
    Ok(notifier)
}

/// Extract node_id from a CallEvent (if present).
fn extract_node_id_from_call_event(event: &CallEvent) -> Option<String> {
    match event {
        CallEvent::Initiated { node_id, .. }
        | CallEvent::Ringing { node_id, .. }
        | CallEvent::Progress { node_id, .. }
        | CallEvent::Answered { node_id, .. }
        | CallEvent::Ended { node_id, .. }
        | CallEvent::Failed { node_id, .. } => node_id.clone(),
        CallEvent::Emergency { node_id, .. }
        | CallEvent::EmergencyCompleted { node_id, .. }
        | CallEvent::EmergencyNotificationFailed { node_id, .. } => node_id.clone(),
        CallEvent::Parked { .. }
        | CallEvent::Unparked { .. }
        | CallEvent::ParkTimedOut { .. }
        | CallEvent::QualityPoor { .. }
        | CallEvent::Held { .. }
        | CallEvent::Resumed { .. }
        | CallEvent::Transcript { .. }
        | CallEvent::PartyJoined { .. }
        | CallEvent::PartyLeft { .. } => None,
    }
}

/// Background task to broadcast events from both event buses (this
/// region's and what bridges brought in from others) to connections.
async fn event_broadcast_task(
    event_bus: Arc<InMemoryEventBus>,
    remote_event_bus: Arc<InMemoryEventBus>,
    manager: Arc<ConnectionManager>,
    call_store: Arc<CallStateStore>,
) {
    use fcp_events::{EventFilter, EventSubscriber};

    // Subscribe to all events on both buses
    let mut local = match event_bus.subscribe(EventFilter::new()).await {
        Ok(stream) => stream,
        Err(e) => {
            error!(error = %e, "Failed to subscribe to event bus");
            return;
        }
    };
    let mut remote = match remote_event_bus.subscribe(EventFilter::new()).await {
        Ok(stream) => stream,
        Err(e) => {
            error!(error = %e, "Failed to subscribe to remote event bus");
            return;
        }
    };

    info!("Event broadcast task started");

    loop {
        let next = tokio::select! {
            e = local.next() => e,
            e = remote.next() => e,
        };
        match next {
            Some(event) => {
                let event_tenant = resolve_event_tenant_id(&event, &call_store);
                // Broadcast to WebSocket connections
                // (State tracking is done in ingest_handler to avoid double-processing)
                manager.publish(event, event_tenant.as_ref());
            }
            None => {
                error!("Event stream ended unexpectedly");
                tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
            }
        }
    }
}

fn resolve_event_tenant_id(event: &PlatformEvent, call_store: &CallStateStore) -> Option<TenantId> {
    if let Some(tenant_id) = event.tenant_id() {
        return Some(*tenant_id);
    }

    let call_id = event.call_id()?;
    call_store
        .get_call(&call_id.to_string())
        .and_then(|call| call.tenant_id.parse::<TenantId>().ok())
}

/// Background task to clean up stale calls, expired registrations, and check node health.
async fn stale_cleanup_task(
    call_store: Arc<CallStateStore>,
    registration_store: Arc<RegistrationStateStore>,
    node_registry: Arc<NodeRegistry>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(30));

    info!("Stale cleanup task started (30s interval)");

    loop {
        interval.tick().await;

        // Check for stale nodes
        let offline_nodes = node_registry.check_stale_nodes();
        if offline_nodes > 0 {
            warn!(count = offline_nodes, "Nodes marked offline");
        }

        // Clean up ended calls older than 5 minutes
        let removed_calls = call_store.cleanup_stale(Duration::from_secs(300));
        if removed_calls > 0 {
            debug!(count = removed_calls, "Cleaned up stale ended calls");
        }

        // Clean up expired registrations
        let expired_regs = registration_store.cleanup_expired();
        if expired_regs > 0 {
            debug!(count = expired_regs, "Cleaned up expired registrations");
        }

        // Optionally remove nodes that have been offline for more than 10 minutes
        let removed_nodes = node_registry.remove_stale_nodes(Duration::from_secs(600));
        if removed_nodes > 0 {
            info!(count = removed_nodes, "Removed stale offline nodes");
        }
    }
}

/// Background task that reads events from a Redis Stream (consumer group).
///
/// This replaces the HTTP `/ingest` endpoint for clustered deployments.
/// Events published by any fcp-call-manager node are durably stored in the
/// Redis Stream and consumed here with at-least-once delivery.
///
/// Entries a bridge relayed from another region go to `remote_event_bus`
/// (WebSocket clients and state, no webhooks); everything else to
/// `event_bus`.
#[cfg(feature = "redis-events")]
/// What the stream consumer hands each event to before acknowledging
/// it: the two consumers whose work nothing else would do.
#[cfg(feature = "redis-events")]
struct StreamTakers {
    /// Read per batch: what delivers now.
    deliverers: Deliverers,
    /// An entry delivered this long ago and not acknowledged belongs to
    /// a consumer that has gone (`[event_bus] claim_idle_secs`).
    claim_idle: Duration,
}

/// Batches handed over and not yet acknowledged, at most.
#[cfg(feature = "redis-events")]
const BATCHES_IN_HAND: usize = 16;

#[cfg(feature = "redis-events")]
async fn redis_stream_consumer_task(
    consumer: fcp_storage_redis::event_bus::RedisStreamConsumer,
    event_bus: Arc<InMemoryEventBus>,
    remote_event_bus: Arc<InMemoryEventBus>,
    call_store: Arc<CallStateStore>,
    registration_store: Arc<RegistrationStateStore>,
    node_registry: Arc<NodeRegistry>,
    takers: StreamTakers,
) {
    info!("Redis stream consumer task running");
    let consumer = Arc::new(consumer);
    let takers = Arc::new(takers);
    let in_hand = Arc::new(tokio::sync::Semaphore::new(BATCHES_IN_HAND));
    let claim_every = (takers.claim_idle / 2).max(Duration::from_secs(1));
    // Claim at once: what a killed run of this server, or a peer that has
    // gone, was handed and never acknowledged.
    let mut last_claim = tokio::time::Instant::now() - claim_every;

    loop {
        let entries = if last_claim.elapsed() >= claim_every {
            last_claim = tokio::time::Instant::now();
            match consumer.claim_stale(takers.claim_idle, 100).await {
                Ok(claimed) if !claimed.is_empty() => {
                    warn!(
                        count = claimed.len(),
                        "Claimed events a consumer was handed and never acknowledged"
                    );
                    Ok(claimed)
                }
                Ok(_) => consumer.read_entries(100, 2000).await,
                Err(e) => Err(e),
            }
        } else {
            consumer.read_entries(100, 2000).await
        };
        match entries {
            Ok(entries) => {
                if entries.is_empty() {
                    continue;
                }

                let mut ack_now = Vec::new();
                let mut handed = Vec::new();

                for entry in entries {
                    let relayed = entry.envelope.relayed;
                    let from_site = entry.envelope.origin_site.is_some();
                    let node_id = entry.envelope.node_id;
                    let event = entry.envelope.event;
                    // Process event for state tracking, under the node
                    // that published it.
                    process_event_for_state(
                        &event,
                        &call_store,
                        &registration_store,
                        &node_registry,
                        Some(&node_id),
                    );

                    // Publish for WebSocket broadcast; an event that
                    // happened in this region also goes to its webhooks
                    // and the notifier.
                    if relayed {
                        let _ = remote_event_bus.publish(event).await;
                        ack_now.push(entry.id);
                    } else {
                        let _ = event_bus.publish(event.clone()).await;
                        handed.push((entry.id, event, from_site));
                    }
                }

                if !ack_now.is_empty() {
                    if let Err(e) = consumer.ack(&ack_now).await {
                        error!(error = %e, "Failed to acknowledge Redis stream events");
                    }
                }
                if handed.is_empty() {
                    continue;
                }
                // Hand the batch over beside the next read; at most
                // BATCHES_IN_HAND at once, so a slow receiver holds the
                // stream back rather than the server's memory.
                let permit = match Arc::clone(&in_hand).acquire_owned().await {
                    Ok(permit) => permit,
                    Err(_) => return,
                };
                let consumer = Arc::clone(&consumer);
                let takers = Arc::clone(&takers);
                tokio::spawn(async move {
                    let _permit = permit;
                    let done = hand_over(&consumer, &takers, handed).await;
                    if let Err(e) = consumer.ack(&done).await {
                        // Claimed and handed over again; neither consumer
                        // delivers twice.
                        error!(error = %e, "Failed to acknowledge Redis stream events");
                    } else {
                        debug!(count = done.len(), "Acknowledged Redis stream events");
                    }
                });
            }
            Err(e) => {
                error!(error = %e, "Redis stream read failed, retrying in 2s...");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

/// The SNMP emitter's reader (`docs/SNMP.md` §2.2): its own consumer
/// group on the stream, so a slow manager holds back no webhook. An entry
/// from another region is that region's emitter's; one the emitter could
/// not pair in the alarm table is left to be claimed and taken again.
#[cfg(feature = "redis-events")]
async fn snmp_consumer_task(
    consumer: fcp_storage_redis::event_bus::RedisStreamConsumer,
    emitter: Arc<snmp::Emitter>,
    claim_idle: Duration,
) {
    let consumer = Arc::new(consumer);
    let in_hand = Arc::new(tokio::sync::Semaphore::new(BATCHES_IN_HAND));
    let claim_every = (claim_idle / 2).max(Duration::from_secs(1));
    let mut last_claim = tokio::time::Instant::now() - claim_every;
    loop {
        let entries = if last_claim.elapsed() >= claim_every {
            last_claim = tokio::time::Instant::now();
            match consumer.claim_stale(claim_idle, 100).await {
                Ok(claimed) if !claimed.is_empty() => Ok(claimed),
                Ok(_) => consumer.read_entries(100, 2000).await,
                Err(e) => Err(e),
            }
        } else {
            consumer.read_entries(100, 2000).await
        };
        let entries = match entries {
            Ok(entries) => entries,
            Err(e) => {
                error!(error = %e, "SNMP: the stream cannot be read, retrying in 2s");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        if entries.is_empty() {
            continue;
        }
        let mut ack_now = Vec::new();
        let mut waiting = Vec::new();
        for entry in entries {
            if entry.envelope.relayed {
                ack_now.push(entry.id);
                continue;
            }
            match emitter.take(&entry.id, &entry.envelope).await {
                Ok(done) if done.is_empty() => ack_now.push(entry.id),
                Ok(done) => waiting.push((entry.id, done)),
                Err(e) => {
                    warn!(error = %e, entry = %entry.id, "SNMP: an event is left to be taken again")
                }
            }
        }
        if !ack_now.is_empty() {
            if let Err(e) = consumer.ack(&ack_now).await {
                error!(error = %e, "SNMP: events not acknowledged");
            }
        }
        if waiting.is_empty() {
            continue;
        }
        let Ok(permit) = Arc::clone(&in_hand).acquire_owned().await else {
            return;
        };
        let consumer = Arc::clone(&consumer);
        tokio::spawn(async move {
            let _permit = permit;
            let mut ids = Vec::with_capacity(waiting.len());
            for (id, done) in waiting {
                for rx in done {
                    let _ = rx.await;
                }
                ids.push(id);
            }
            if let Err(e) = consumer.ack(&ids).await {
                error!(error = %e, "SNMP: events not acknowledged");
            }
        });
    }
}

/// Give each event to the webhooks, the voicemail mailer and then the
/// notifier; the ids of those all have. An event whose webhooks could not
/// be logged, or whose email could not be queued, is left unacknowledged,
/// to be claimed and handed over again.
#[cfg(feature = "redis-events")]
async fn hand_over(
    consumer: &fcp_storage_redis::event_bus::RedisStreamConsumer,
    takers: &StreamTakers,
    handed: Vec<(String, fcp_events::PlatformEvent, bool)>,
) -> Vec<String> {
    let webhooks = takers.deliverers.webhooks.get();
    let mailer = takers.deliverers.mailer.get();
    let notifier = takers.deliverers.notifier.get();
    let mut done = Vec::with_capacity(handed.len());
    let mut kept = Vec::with_capacity(handed.len());
    for (id, event, from_site) in handed {
        if let Some(webhooks) = &webhooks {
            let key = format!("{}/{id}", consumer.stream_key());
            if let Err(e) = webhooks.take(&key, &event).await {
                warn!(error = %e, entry = %id, "Webhooks not logged for an event; it will be handed over again");
                continue;
            }
        }
        // Queued by message, so an event handed over again queues nothing.
        // A site's voicemail is emailed at the site, where its message and
        // audio are (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.7).
        if let Some(mailer) = mailer.as_ref().filter(|_| !from_site) {
            if let Err(e) = mailer.on_event(&event).await {
                warn!(error = %e, entry = %id, "Voicemail email not queued; the event will be handed over again");
                continue;
            }
        }
        kept.push((id, event));
    }
    for (id, event) in kept {
        if let Some(notifier) = &notifier {
            notifier.on_event(&event).await;
        }
        done.push(id);
    }
    done
}

/// Graceful shutdown signal handler
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("Failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("Failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            info!("Received Ctrl+C signal");
        }
        _ = terminate => {
            info!("Received SIGTERM signal");
        }
    }

    info!("Initiating graceful shutdown");
}

/// What delivers events beyond this server's WebSocket clients, as the
/// settings say now (`docs/LIVE_SETTINGS.md` L4).
#[derive(Clone, Default)]
struct Deliverers {
    webhooks: fcp_core::live::Slot<Option<Arc<WebhookDispatcher>>>,
    notifier: fcp_core::live::Slot<Option<Arc<fcp_notify::EmergencyNotifier>>>,
    mailer: fcp_core::live::Slot<Option<Arc<fcp_notify::voicemail::VoicemailMailer>>>,
}

/// The webhooks, the emergency notifier, voicemail by email and the Redis
/// stream with its bridge: made at the start, and made again whole when
/// `[webhook]`, `[notifications]`, `[voicemail_email]`, `[event_bus]` or
/// `[auth] token` change (`docs/LIVE_SETTINGS.md` L4). An event the stream
/// handed out while they were made again is claimed by the new consumer and
/// handed over again; neither the webhooks nor the notifier deliver twice.
struct Delivery {
    /// The database, opened when webhooks or notifications first need it.
    storage: tokio::sync::Mutex<Option<Arc<storage::StorageResult>>>,
    event_bus: Arc<InMemoryEventBus>,
    remote_event_bus: Arc<InMemoryEventBus>,
    call_store: Arc<CallStateStore>,
    registration_store: Arc<RegistrationStateStore>,
    node_registry: Arc<NodeRegistry>,
    /// Where the mailer's events go: the stream while there is one.
    mailer_events: Arc<StreamOrLocal>,
    local_region: fcp_core::live::Slot<Option<String>>,
    /// `FCP_EVENTS_NOTIFY_CALL_TOKEN`, laid on `[notifications.call]`.
    notify_call_token: Option<String>,
    deliverers: Deliverers,
    /// Where `/ingest` puts what it is given when the bus is Redis: the
    /// stream every events server in this region consumes and the bridge
    /// forwards, so an event a conference server, IVR or voicemail server
    /// posted here reaches every subscriber and every region
    /// (`docs/DEPLOYMENT_GAPS.md` §1.6). `None` on the in-memory bus,
    /// where `/ingest` delivers to this process alone.
    #[cfg(feature = "redis-events")]
    ingest_bus: fcp_core::live::Slot<Option<Arc<fcp_storage_redis::event_bus::RedisEventBus>>>,
    /// Cross-region event bridge, when peer regions are configured.
    #[cfg(feature = "redis-events")]
    bridge: fcp_core::live::Slot<Option<Arc<fcp_storage_redis::event_bus::EventBridge>>>,
    tasks: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
    remaking: tokio::sync::Mutex<()>,
    /// This server's SNMP engine, for the emitter's traps and informs.
    #[cfg_attr(not(feature = "redis-events"), allow(dead_code))]
    snmp_engine: Arc<fcp_snmp::LocalEngine>,
    /// What the emitter sent, for `/metrics`; kept across remakes.
    #[cfg(feature = "redis-events")]
    snmp_counters: Arc<snmp::Counters>,
}

impl Delivery {
    /// Make everything again when what it is made from changes.
    fn follow(self: &Arc<Self>, mut settings: tokio::sync::watch::Receiver<Arc<EventsConfig>>) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let key = |c: &EventsConfig| {
                serde_json::to_value((
                    &c.webhook,
                    &c.notifications,
                    &c.voicemail_email,
                    &c.event_bus,
                    &c.auth.token,
                    // The region events are stamped and bridged with (L5).
                    &c.cluster.region,
                    &c.snmp,
                ))
                .ok()
            };
            let mut was = key(&settings.borrow_and_update());
            while settings.changed().await.is_ok() {
                let now = settings.borrow_and_update().clone();
                let next = key(&now);
                if next != was {
                    was = next;
                    info!("Delivery settings changed: webhooks, notifier, mailer, SNMP and stream made again");
                    this.start(&now).await;
                }
            }
        });
    }

    /// The database while webhooks or notifications want it, opened the
    /// first time they do.
    async fn storage(&self, url: &str) -> anyhow::Result<Arc<storage::StorageResult>> {
        let mut held = self.storage.lock().await;
        if let Some(storage) = held.as_ref() {
            return Ok(Arc::clone(storage));
        }
        let storage = Arc::new(
            storage::initialize_storage(url)
                .await
                .context("webhooks or notifications are on, and their store cannot be opened")?,
        );
        *held = Some(Arc::clone(&storage));
        Ok(storage)
    }

    /// Stop what runs, and make it again from `config`.
    async fn start(&self, config: &EventsConfig) {
        let _remaking = self.remaking.lock().await;
        self.local_region.set(fcp_core::region::resolve_region(
            config.cluster.region.as_deref(),
        ));
        for task in self
            .tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
        {
            task.abort();
        }
        let mut config = config.clone();
        if let (Some(token), Some(call)) = (
            self.notify_call_token.as_ref(),
            config.notifications.call.as_mut(),
        ) {
            call.auth_token = Some(token.clone());
        }
        let mut tasks = Vec::new();
        let mut failed: Vec<String> = Vec::new();

        // Whether this server delivers emergency notifications: it is asked
        // to, and it has somewhere to deliver to (`docs/E911_BLOCK_2.md` §8).
        let notifications_wanted = config.notifications.enabled
            && (config.notifications.has_channel() || config.webhook.enabled);
        let storage = if config.webhook.enabled || notifications_wanted {
            match self.storage(&config.webhook.database_url).await {
                Ok(storage) => Some(storage),
                Err(e) => {
                    error!(error = %e, "No database: webhooks, notifications and voicemail email are not delivered");
                    failed.push(format!("{e:#}"));
                    None
                }
            }
        } else {
            None
        };

        // With Redis as the bus, the stream consumer hands each event to the
        // webhooks and the notifier and acknowledges it only once they have
        // it, so a server killed with events in hand is handed them again
        // (`docs/DEEP_TESTING.md` D5b). The in-memory bus they would
        // otherwise follow acknowledges nothing and drops what a slow
        // follower falls behind on.
        let stream_takes = cfg!(feature = "redis-events")
            && config.event_bus.bus_type == "redis"
            && config.event_bus.redis_url.is_some();

        let webhooks = match storage.as_ref() {
            Some(storage) if config.webhook.enabled => {
                let webhook_store: Arc<dyn fcp_core::storage::WebhookStore> =
                    storage.pg_storage.clone();
                let dispatcher_config = WebhookDispatcherConfig {
                    request_timeout: Duration::from_secs(config.webhook.request_timeout_secs),
                    max_retries: config.webhook.max_retries,
                    base_retry_delay: Duration::from_secs(config.webhook.base_retry_delay_secs),
                    max_retry_delay: Duration::from_secs(config.webhook.max_retry_delay_secs),
                    max_concurrent: config.webhook.max_concurrent,
                    retry_interval: Duration::from_secs(config.webhook.retry_interval_secs),
                    allow_private_targets: config.webhook.allow_private_targets,
                };
                if config.webhook.allow_private_targets {
                    warn!("[webhook] allow_private_targets: webhooks may reach loopback and private addresses");
                }
                let dispatcher = Arc::new(WebhookDispatcher::new(webhook_store, dispatcher_config));
                if !stream_takes {
                    tasks.push(fcp_webhooks::spawn_webhook_consumer(
                        self.event_bus.clone() as Arc<dyn EventSubscriber>,
                        dispatcher.clone(),
                    ));
                }
                tasks.push(fcp_webhooks::dispatcher::spawn_retry_processor(
                    dispatcher.clone(),
                ));
                info!("Webhook dispatcher started");
                Some(dispatcher)
            }
            _ => {
                info!("Webhook dispatching disabled");
                None
            }
        };

        // On-site notification of emergency calls (Kari's Law,
        // `docs/E911_BLOCK_2.md` §8): the notifier consumes `call.emergency`
        // beside the webhook dispatcher.
        let notifier = match storage.as_ref() {
            Some(storage) if notifications_wanted => {
                match build_notifier(
                    &config.notifications,
                    storage,
                    self.event_bus.clone(),
                    webhooks.clone(),
                )
                .await
                {
                    Ok(notifier) => {
                        let notifier = Arc::new(notifier);
                        if !stream_takes {
                            tasks.push(fcp_notify::spawn_event_consumer(
                                self.event_bus.clone() as Arc<dyn EventSubscriber>,
                                Arc::clone(&notifier),
                            ));
                        }
                        tasks.push(fcp_notify::spawn_retry_processor(
                            Arc::clone(&notifier),
                            Duration::from_secs(config.notifications.retry_interval_secs.max(1)),
                        ));
                        info!(
                            channels = ?notifier.kinds().iter().map(|k| k.to_string()).collect::<Vec<_>>(),
                            "Emergency notifier started"
                        );
                        Some(notifier)
                    }
                    Err(e) => {
                        // A notifier that cannot start must be loud: without
                        // it nobody is told an emergency call was placed.
                        error!(error = %e, "Emergency notifier not started");
                        failed.push(format!("notifier: {e:#}"));
                        None
                    }
                }
            }
            _ => {
                if notifications_wanted {
                    warn!(
                        "Emergency notifications need PostgreSQL storage (webhook.database_url); nobody will be told about emergency calls"
                    );
                } else {
                    info!(
                        "Emergency notifications not delivered from this server: configure [notifications.smtp], [notifications.sms] or [notifications.call], or enable webhooks"
                    );
                }
                None
            }
        };

        // Voicemail by email (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.6),
        // wherever this server has its database. What it says goes on the
        // stream once there is one, so the call managers hear a message
        // deleted (the lamp) and the webhooks hear `email.failed`.
        let mailer = match storage.as_ref() {
            Some(storage) if config.voicemail_email.enabled => {
                match build_mailer(
                    &config,
                    storage,
                    Arc::clone(&self.mailer_events) as Arc<dyn EventPublisher>,
                )
                .await
                {
                    Ok(mailer) => {
                        let mailer = Arc::new(mailer);
                        if !stream_takes {
                            tasks.push(fcp_notify::voicemail::spawn_event_consumer(
                                self.event_bus.clone() as Arc<dyn EventSubscriber>,
                                Arc::clone(&mailer),
                            ));
                        }
                        tasks.push(fcp_notify::voicemail::spawn_mailer(
                            Arc::clone(&mailer),
                            Duration::from_secs(config.voicemail_email.interval_secs.max(1)),
                        ));
                        info!(
                            audio_from_admin = config.voicemail_email.admin_url.is_some(),
                            "Voicemail mailer started"
                        );
                        Some(mailer)
                    }
                    Err(e) => {
                        error!(error = %e, "Voicemail mailer not started");
                        failed.push(format!("mailer: {e:#}"));
                        None
                    }
                }
            }
            _ => {
                if config.voicemail_email.enabled {
                    info!("Voicemail is not emailed from this server: it has no database ([webhook] database_url)");
                }
                None
            }
        };

        self.deliverers.webhooks.set(webhooks);
        self.deliverers.notifier.set(notifier);
        self.deliverers.mailer.set(mailer);

        #[cfg(feature = "redis-events")]
        if let Err(e) = self.start_stream(&config, &mut tasks).await {
            failed.push(e);
        }
        #[cfg(feature = "redis-events")]
        if let Err(e) = self.start_snmp(&config, storage.as_ref(), &mut tasks).await {
            failed.push(e);
        }

        *self.tasks.lock().unwrap_or_else(|e| e.into_inner()) = tasks;
        fcp_core::live::report_rebuild("delivery", (!failed.is_empty()).then(|| failed.join("; ")));
    }

    /// The SNMP emitter, on the Redis bus where this server has its
    /// database (`docs/SNMP.md` §2.2).
    #[cfg(feature = "redis-events")]
    async fn start_snmp(
        &self,
        config: &EventsConfig,
        storage: Option<&Arc<storage::StorageResult>>,
        tasks: &mut Vec<tokio::task::JoinHandle<()>>,
    ) -> Result<(), String> {
        if !config.snmp.enabled || config.event_bus.bus_type != "redis" {
            return Ok(());
        }
        let (Some(storage), Some(redis_url)) = (storage, config.event_bus.redis_url.as_ref())
        else {
            info!("SNMP traps are not sent from this server: it has no database ([webhook] database_url, with webhooks or notifications on)");
            return Ok(());
        };
        let redis = fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: redis_url.clone(),
            key_prefix: config.event_bus.redis_key_prefix.clone(),
        })
        .await
        .map_err(|e| format!("snmp: {e}"))?;
        // Its lag on the beacon, read on the shared connection.
        watch_stream_lag(
            "snmp_event",
            fcp_storage_redis::event_bus::RedisStreamConsumer::new(
                redis.clone(),
                format!("{}event_stream", config.event_bus.redis_key_prefix),
                config.snmp.consumer_group.clone(),
                config
                    .event_bus
                    .consumer(&config.service.node_id)
                    .to_string(),
            ),
        );
        // Its reader blocks, as the main one does: a connection of its own.
        let reading = redis.detached().await.unwrap_or(redis);
        let consumer = fcp_storage_redis::event_bus::RedisStreamConsumer::new(
            reading,
            format!("{}event_stream", config.event_bus.redis_key_prefix),
            config.snmp.consumer_group.clone(),
            config
                .event_bus
                .consumer(&config.service.node_id)
                .to_string(),
        );
        // A new group starts at what comes next: the stream's history is
        // not news to a manager.
        consumer
            .ensure_group_at("$")
            .await
            .map_err(|e| format!("snmp consumer group: {e}"))?;
        let me = fcp_snmp::notify::Origin {
            node_id: config.service.node_id.clone(),
            service_kind: "events-server".into(),
            host: std::fs::read_to_string("/proc/sys/kernel/hostname")
                .map(|h| h.trim().to_string())
                .unwrap_or_default(),
            region: self.local_region.get().unwrap_or_default(),
            site_id: String::new(),
        };
        let emitter = snmp::Emitter::new(
            storage.pg_storage.clone(),
            storage.pg_storage.clone(),
            Arc::clone(&self.snmp_engine),
            config.snmp.clone(),
            me,
            Arc::clone(&self.snmp_counters),
        )
        .await
        .map_err(|e| format!("snmp: {e:#}"))?;
        tasks.push(tokio::spawn(snmp_consumer_task(
            consumer,
            emitter,
            Duration::from_secs(config.event_bus.claim_idle_secs.max(1)),
        )));
        info!(
            engine_id = %hex::encode(self.snmp_engine.id()),
            group = %config.snmp.consumer_group,
            "SNMP emitter started"
        );
        Ok(())
    }

    /// The Redis stream consumer, the stream `/ingest` writes to and the
    /// cross-region bridge, while the bus is Redis.
    #[cfg(feature = "redis-events")]
    async fn start_stream(
        &self,
        config: &EventsConfig,
        tasks: &mut Vec<tokio::task::JoinHandle<()>>,
    ) -> Result<(), String> {
        self.ingest_bus.set(None);
        self.bridge.set(None);
        self.mailer_events.set_stream(None);
        if config.event_bus.bus_type != "redis" {
            return Ok(());
        }
        let Some(redis_url) = config.event_bus.redis_url.as_ref() else {
            warn!("event_bus.bus_type = \"redis\" but redis_url is not set");
            return Ok(());
        };
        let redis_config = fcp_storage_redis::RedisConfig {
            url: redis_url.clone(),
            key_prefix: config.event_bus.redis_key_prefix.clone(),
        };
        let redis_storage = match fcp_storage_redis::RedisStorage::new(redis_config).await {
            Ok(redis) => redis,
            Err(e) => {
                error!(error = %e, "Failed to connect to Redis for event streaming");
                return Err(format!("event stream: {e}"));
            }
        };
        let stream_key = format!("{}event_stream", config.event_bus.redis_key_prefix);
        // The reader blocks (`XREADGROUP … BLOCK`): on the shared,
        // multiplexed connection every `/ingest` write would wait behind it
        // (#378).
        let reading = match redis_storage.detached().await {
            Ok(detached) => detached,
            Err(e) => {
                warn!(error = %e, "No separate Redis connection for the stream reader; sharing one");
                redis_storage.clone()
            }
        };
        let consumer_name = config
            .event_bus
            .consumer(&config.service.node_id)
            .to_string();
        // Its lag on the beacon (docs/SNMP.md §2.4), read on the shared
        // connection: XINFO does not block.
        watch_stream_lag(
            "event",
            fcp_storage_redis::event_bus::RedisStreamConsumer::new(
                redis_storage.clone(),
                stream_key.clone(),
                config.event_bus.consumer_group.clone(),
                consumer_name.clone(),
            ),
        );
        let consumer = fcp_storage_redis::event_bus::RedisStreamConsumer::new(
            reading,
            stream_key,
            config.event_bus.consumer_group.clone(),
            consumer_name.clone(),
        );
        let mut result = Ok(());
        if let Err(e) = consumer.ensure_group().await {
            error!(error = %e, "Failed to create Redis consumer group");
            result = Err(format!("consumer group: {e}"));
        } else {
            let takers = StreamTakers {
                deliverers: self.deliverers.clone(),
                claim_idle: Duration::from_secs(config.event_bus.claim_idle_secs.max(1)),
            };
            tasks.push(tokio::spawn(redis_stream_consumer_task(
                consumer,
                self.event_bus.clone(),
                self.remote_event_bus.clone(),
                self.call_store.clone(),
                self.registration_store.clone(),
                self.node_registry.clone(),
                takers,
            )));
            info!("Redis stream consumer started; HTTP /ingest writes to the stream");
        }

        // What /ingest posts goes on the stream in this server's region,
        // under the posting node's id.
        let stream = Arc::new(
            fcp_storage_redis::event_bus::RedisEventBus::new(
                redis_storage.clone(),
                config.service.node_id.clone(),
            )
            .with_region(self.local_region.get()),
        );
        self.mailer_events
            .set_stream(Some(Arc::clone(&stream) as Arc<dyn EventPublisher>));
        self.ingest_bus.set(Some(stream));

        // Cross-region fan-out: forward this region's events to every
        // configured peer region.
        if !config.event_bus.peer_regions.is_empty() {
            let peers = config
                .event_bus
                .peer_regions
                .iter()
                .map(|p| fcp_storage_redis::event_bus::PeerRegion {
                    region: p.region.clone(),
                    redis_url: p.redis_url.clone(),
                    key_prefix: p
                        .key_prefix
                        .clone()
                        .unwrap_or_else(|| config.event_bus.redis_key_prefix.clone()),
                })
                .collect::<Vec<_>>();
            let bridge = Arc::new(fcp_storage_redis::event_bus::EventBridge::new(
                redis_storage.clone(),
                self.local_region.get(),
                consumer_name,
                peers,
            ));
            tasks.extend(bridge.spawn());
            info!(
                local_region = self.local_region.get().as_deref().unwrap_or("-"),
                peers = ?config.event_bus.peer_regions.iter().map(|p| p.region.as_str()).collect::<Vec<_>>(),
                "Cross-region event bridge started"
            );
            self.bridge.set(Some(bridge));
        }
        result
    }
}

/// Keep `<name>_lag` (entries not yet delivered to the group) and
/// `<name>_pending` (delivered, not acknowledged) on the service beacon,
/// read every five seconds (`docs/SNMP.md` §2.4).
#[cfg(feature = "storage-redis")]
fn watch_stream_lag(
    name: &'static str,
    consumer: fcp_storage_redis::event_bus::RedisStreamConsumer,
) {
    use std::sync::atomic::{AtomicU64, Ordering};
    // u64::MAX: not known (yet, or Redis older than 7).
    let lag = Arc::new(AtomicU64::new(u64::MAX));
    let pending = Arc::new(AtomicU64::new(u64::MAX));
    for (key, value) in [("lag", &lag), ("pending", &pending)] {
        let value = Arc::downgrade(value);
        fcp_core::service_health::set_gauge(
            &format!("{name}_{key}"),
            Arc::new(move || {
                value
                    .upgrade()
                    .map(|v| v.load(Ordering::Relaxed))
                    .filter(|v| *v != u64::MAX)
            }),
        );
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            match consumer.lag().await {
                Ok((l, p)) => {
                    lag.store(l.unwrap_or(u64::MAX), Ordering::Relaxed);
                    pending.store(p, Ordering::Relaxed);
                }
                Err(e) => debug!(error = %e, stream = name, "Could not read the stream's lag"),
            }
        }
    });
}
