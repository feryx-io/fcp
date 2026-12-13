//! FCP API Gateway - Public-facing API with caching and rate limiting
//!
//! This binary provides the API Gateway for FCP, handling:
//!
//! - Request routing to backend services (admin, events, jobs)
//! - Response caching (Redis-backed for GET requests)
//! - Rate limiting (token bucket algorithm)
//! - CORS handling
//! - Request/response logging
//! - Health checks

use anyhow::{Context, Result};
use axum::{
    extract::State,
    http::Method,
    middleware,
    response::{IntoResponse, Json},
    routing::get,
    Router,
};
use clap::Parser;
use serde_json::json;
use tokio::signal;
use tower_http::{
    compression::CompressionLayer,
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};
use tracing::{info, warn};

mod cache;
mod cli;
mod config;
mod health;
mod proxy;
mod rate_limit;

use cli::Cli;

/// Initialize tracing/logging for fcp-api-gateway.
fn init_tracing(logging: &config::LoggingConfig) -> Result<()> {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    fcp_cluster::logging::init(&logging.level, &logging.format, true)
}

/// Health check handler
async fn health_check() -> impl IntoResponse {
    Json(json!({
        "status": "healthy",
        "service": "fcp-api-gateway",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

/// Gateway status: the last background probe of every backend
/// (`crate::health`), never a probe made on request.
async fn gateway_status(State(proxy_state): State<proxy::ProxyState>) -> impl IntoResponse {
    Json(proxy_state.health.report(&proxy_state.config.get()))
}

/// The gateway has no startup checks of its own beyond reading.
fn no_checks(_: &config::GatewayConfig) -> Result<()> {
    Ok(())
}

/// The command line's and environment's overrides (`FCP_GATEWAY_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("redis.url", given(&cli.redis_url))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    if let Some(bind) = given(&cli.bind_addr) {
        let addr: std::net::SocketAddr = bind.parse().context("Invalid bind address format")?;
        pins.set("gateway.bind_address", Some(addr));
    }
    Ok(pins)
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
        fcp_settings::read_file(cli.config.as_deref(), "fcp-api-gateway.toml"),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let (file_config, options) = fcp_settings::client::prepare::<config::GatewayConfig>(
        "api-gateway",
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
        return fcp_settings::client::check_config::<config::GatewayConfig>(&options, no_checks);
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
        init_tracing(&logging).context("Failed to initialize tracing")?;
    }

    info!(
        version = env!("CARGO_PKG_VERSION"),
        service = "fcp-api-gateway",
        "Starting FCP API Gateway"
    );

    let settings =
        fcp_settings::client::SettingsClient::<config::GatewayConfig>::start(options, no_checks)
            .await?;
    // What this process starts on. Live settings are read per request
    // through `settings`; restart-only ones stay as they are here until
    // the next start.
    let config: config::GatewayConfig = (*settings.current()).clone();

    // Create shared state
    let whole = settings.section(|c: &config::GatewayConfig| c.clone());
    let proxy_state = proxy::ProxyState::new(whole.clone());
    proxy_state
        .health
        .spawn_probes(proxy_state.client.clone(), whole);
    let cache_state = cache::CacheState::new(
        &config.redis,
        settings.section(|c: &config::GatewayConfig| c.cache.clone()),
    );
    let rate_limiter_state = rate_limit::RateLimiterState::new(
        settings.section(|c: &config::GatewayConfig| c.rate_limit.clone()),
    );

    // The router with its CORS and compression as the settings have them,
    // built again when they change (`docs/LIVE_SETTINGS.md` L4); its state
    // is shared, so a new router keeps the cache, limits and backends.
    let build = {
        let (proxy_state, cache_state, rate_limiter_state) = (
            proxy_state.clone(),
            cache_state.clone(),
            rate_limiter_state.clone(),
        );
        move |config: &config::GatewayConfig| {
            build_router(
                config,
                proxy_state.clone(),
                cache_state.clone(),
                rate_limiter_state.clone(),
            )
        }
    };
    let current = fcp_core::live::Slot::new(build(&config));
    {
        let current = current.clone();
        let mut layers = settings
            .section(|c: &config::GatewayConfig| (c.cors.clone(), c.gateway.compression_enabled));
        let settings = settings.clone();
        tokio::spawn(async move {
            while layers.changed().await.is_ok() {
                current.set(build(&settings.current()));
                info!("CORS and compression changed");
            }
        });
    }
    let app = Router::new().fallback(move |request: axum::extract::Request| {
        let router = current.get();
        async move {
            use tower::ServiceExt;
            match router.oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }
    });

    // Start server
    let bind_addr = config.gateway.bind_address;
    info!(
        bind = %bind_addr,
        cache_enabled = config.cache.enabled,
        rate_limit_enabled = config.rate_limit.enabled,
        compression_enabled = config.gateway.compression_enabled,
        "Starting API Gateway server"
    );

    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    info!("API Gateway listening on {}", bind_addr);

    // Say this process is there (`docs/SERVICES.md`).
    let beacon = fcp_cluster::ServiceBeacon::new(
        fcp_cluster::ServiceIdentity::new(&config.service.node_id, "api_gateway").http(bind_addr),
    )
    // The address as it is now (`docs/LIVE_SETTINGS.md` L5).
    .identity_now({
        let http = settings.section(|c: &config::GatewayConfig| c.gateway.bind_address);
        move |i| i.http_address = Some(http.get().to_string())
    })
    // The store's version each tick, and what this node applied.
    .settings(settings.beacon())
    .start(fcp_storage_redis::RedisConfig {
        url: config.redis.url.clone(),
        ..Default::default()
    });

    // Spawn server task, its address followed (`docs/LIVE_SETTINGS.md` L5)
    let address = settings.section(|c: &config::GatewayConfig| c.gateway.bind_address);
    let server_handle = tokio::spawn(async move {
        fcp_settings::client::serve_following(
            "http",
            listener,
            address,
            fcp_settings::client::REBIND_GRACE,
            move |listener, stop| {
                let app = app.clone();
                async move {
                    if let Err(e) = axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                    )
                    .with_graceful_shutdown(stop)
                    .await
                    {
                        tracing::error!(error = %e, "The http listener failed");
                    }
                }
            },
        )
        .await;
    });

    // Wait for shutdown signal
    info!("FCP API Gateway running. Press Ctrl+C or send SIGTERM to shutdown.");
    shutdown_signal().await;

    // Shutdown server
    server_handle.abort();
    beacon.shutdown().await;

    info!("FCP API Gateway shutdown complete");
    Ok(())
}

/// The gateway's router: its routes, the cache, the rate limiter, CORS and
/// compression as `config` has them.
fn build_router(
    config: &config::GatewayConfig,
    proxy_state: proxy::ProxyState,
    cache_state: cache::CacheState,
    rate_limiter_state: rate_limit::RateLimiterState,
) -> Router {
    // Configure CORS
    let allowed_methods = [
        Method::GET,
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::PATCH,
    ];
    let cors = if config.cors.enabled {
        if config.cors.allow_all_origins {
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(allowed_methods)
                .allow_headers(Any)
        } else if !config.cors.allowed_origins.is_empty() {
            // Parse configured origins into HeaderValues
            let origins: Vec<axum::http::HeaderValue> = config
                .cors
                .allowed_origins
                .iter()
                .filter_map(|o| o.parse().ok())
                .collect();
            CorsLayer::new()
                .allow_origin(origins)
                .allow_methods(allowed_methods)
                .allow_headers([
                    axum::http::header::CONTENT_TYPE,
                    axum::http::header::AUTHORIZATION,
                ])
        } else {
            // No origins configured and allow_all_origins is false — deny all cross-origin
            warn!("CORS enabled but no origins configured and allow_all_origins=false; cross-origin requests will be rejected");
            CorsLayer::new()
                .allow_methods(allowed_methods)
                .allow_headers([
                    axum::http::header::CONTENT_TYPE,
                    axum::http::header::AUTHORIZATION,
                ])
        }
    } else {
        // CORS disabled — no CORS headers at all (browser same-origin policy enforced)
        CorsLayer::new()
    };

    let app = Router::new()
        // Gateway health/status endpoints
        .route("/health", get(health_check))
        .route("/gateway/status", get(gateway_status))
        // All other routes go through proxy
        .fallback(proxy::proxy_handler)
        // Add middleware (executed in reverse order)
        .layer(middleware::from_fn_with_state(
            cache_state,
            cache::cache_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            rate_limiter_state,
            rate_limit::rate_limit_middleware,
        ))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(proxy_state);
    if config.gateway.compression_enabled {
        app.layer(CompressionLayer::new())
    } else {
        app
    }
}

/// Resolve on Ctrl+C or SIGTERM so container orchestrators can stop the
/// service gracefully (`docker stop`, Kubernetes pod termination).
async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("Failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("Failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => info!("Received Ctrl+C"),
        _ = terminate => info!("Received SIGTERM"),
    }
}
