//! fcp-tts — Dedicated shared Text-to-Speech service.
//!
//! Centralizes TTS synthesis so that call-manager, conference, IVR, and admin
//! services share a single Kokoro/cloud TTS backend instead of each spawning
//! their own subprocess.

mod caps;
mod cli;
mod config;
mod routes;
mod state;
mod transcribe;
mod usage;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Request},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Router,
};
use clap::Parser;
use tower_http::cors::CorsLayer;
use tracing::{info, warn};

use crate::config::TtsServerConfig;
use crate::state::AppState;

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    // 1. CLI
    let cli = cli::Cli::parse();

    // 2. The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C8).
    // Without `--config` there is no file: the defaults, and the store.
    let (config_path, file_text) = match cli.config.as_deref() {
        Some(path) => fcp_core::config::check_stage(
            fcp_settings::read_file(Some(std::path::Path::new(path)), "fcp-tts.toml"),
            cli.check_config,
        )?,
        None => (None, None),
    };
    let pins = pins(&cli);
    let (file_config, options) = fcp_settings::client::prepare::<TtsServerConfig>(
        "tts",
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
        return fcp_settings::client::check_config::<TtsServerConfig>(
            &options,
            config::validate_runtime_config,
        );
    }

    // 3. Tracing. Logging is bootstrap: the file's and the pins', before
    // settings arrive.
    {
        let mut logging = file_config.logging.clone();
        if let Some(level) = cli.log_level.as_ref().filter(|l| !l.trim().is_empty()) {
            logging.level = level.clone();
        }
        if let Some(format) = cli.log_format.as_ref().filter(|f| !f.trim().is_empty()) {
            logging.format = format.clone();
        }
        init_tracing(&logging);
    }
    let settings = fcp_settings::client::SettingsClient::<TtsServerConfig>::start(
        options,
        config::validate_runtime_config,
    )
    .await?;
    // What this process starts on. The tokens are read per request through
    // `settings`; restart-only settings stay as they are here until the
    // next start.
    let config: TtsServerConfig = (*settings.current()).clone();

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        bind = %config.http.bind_address,
        file_providers = config.tts.providers.len(),
        file_speech_providers = config.stt.providers.len(),
        "fcp-tts starting"
    );

    // Tenants' speech settings (`docs/TENANT_SPEECH.md`), where the
    // platform's database is named.
    #[allow(clippy::type_complexity)]
    let (speech, accounts, usage): (
        Option<Arc<dyn fcp_core::speech::SpeechSettingsStore>>,
        Option<Arc<dyn fcp_core::speech::SpeechAccountStore>>,
        Option<Arc<usage::UsageCounter>>,
    ) = match &config.storage.database_url {
        Some(url) => {
            let storage = Arc::new(
                fcp_storage_postgres::PostgresStorage::new(
                    fcp_storage_postgres::PostgresConfig::new(url.clone()),
                )
                .await
                .map_err(|e| anyhow::anyhow!("[storage] database_url: {e:#}"))?,
            );
            info!("Tenants' speech settings and accounts read from the database");
            let counter = usage::UsageCounter::new(storage.clone());
            counter.spawn();
            (Some(storage.clone()), Some(storage), Some(counter))
        }
        None => (None, None, None),
    };
    // The providers and recognizers, made from the settings and the stored
    // providers, and made again when the defaults, language, voice or
    // cache size change (`docs/LIVE_SETTINGS.md` L4): a new state and its
    // router take the next request; one that cannot be made keeps the one
    // in use and fails the beacon's `rebuild` check.
    let parts = Arc::new(SpeechParts {
        file_config: file_config.clone(),
        speech,
        accounts,
        usage,
    });
    let auth = settings.section(|c: &TtsServerConfig| c.auth.clone());
    let app_state = build_state(&config, &parts).await?;
    let current = fcp_core::live::Slot::new(build_router(app_state, auth.clone()));
    {
        let (current, parts, settings) = (current.clone(), Arc::clone(&parts), settings.clone());
        let mut made = settings.section(|c: &TtsServerConfig| {
            (
                c.tts.default_provider.clone(),
                c.tts.cache_max_size_mb,
                c.tts.default_language.clone(),
                c.tts.default_voice.clone(),
                c.stt.default_provider.clone(),
                c.stt.language.clone(),
            )
        });
        tokio::spawn(async move {
            while made.changed().await.is_ok() {
                let config = settings.current();
                match build_state(&config, &parts).await {
                    Ok(state) => {
                        current.set(build_router(state, auth.clone()));
                        info!("Speech providers made again");
                        fcp_core::live::report_rebuild("speech", None);
                    }
                    Err(e) => {
                        let error = format!("{e:#}");
                        warn!(error = %error, "Speech providers not made again; those in use are kept");
                        fcp_core::live::report_rebuild("speech", Some(error));
                    }
                }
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

    // 6. Cluster registration (optional)
    #[cfg(feature = "storage-redis")]
    // Membership, joined or not and with what, as the settings say now
    // (`docs/LIVE_SETTINGS.md` L5).
    #[cfg(feature = "storage-redis")]
    let membership = settings.section(membership_of);
    #[cfg(feature = "storage-redis")]
    start_cluster(&config, membership.clone()).await;

    // Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = fcp_cluster::ServiceBeacon::new(
        fcp_cluster::ServiceIdentity::new(&config.service.node_id, "tts")
            .region(fcp_cluster::resolve_region(
                config.cluster.region.as_deref(),
            ))
            .member(config.cluster.enabled)
            .http(&config.http.bind_address),
    )
    .membership_now({
        let membership = membership.clone();
        move || (*membership.get()).clone()
    })
    // The store's version each tick, and what this node applied.
    .settings(settings.beacon())
    // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
    .disks([("tts.cache_dir", config.tts.cache_dir.display().to_string())])
    .start(fcp_storage_redis::RedisConfig {
        url: config.cluster.redis_url.clone(),
        ..Default::default()
    });

    // 7. Bind and serve
    let bind_addr: std::net::SocketAddr = config
        .http
        .bind_address
        .parse()
        .context("Invalid HTTP bind address")?;

    if config.auth.allow_unauthenticated && !bind_addr.ip().is_loopback() {
        warn!(
            bind = %bind_addr,
            "Unauthenticated mode is enabled on a non-loopback address"
        );
    }

    info!(
        bind = %bind_addr,
        default_provider = %config.tts.default_provider,
        "fcp-tts ready"
    );

    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    // The address followed (`docs/LIVE_SETTINGS.md` L5); one that does not
    // parse is refused when saved, and kept out here.
    let address = settings
        .section(move |c: &TtsServerConfig| c.http.bind_address.parse().unwrap_or(bind_addr));
    let shutdown = fcp_settings::client::Shutdown::on(shutdown_signal());
    fcp_settings::client::serve_following(
        "http",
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
    #[cfg(feature = "storage-redis")]
    beacon.shutdown().await;

    info!("fcp-tts shutdown complete");
    Ok(())
}

// ---------------------------------------------------------------------------
// Auth middleware
// ---------------------------------------------------------------------------

async fn require_api_token(auth: Arc<config::AuthSection>, req: Request, next: Next) -> Response {
    // Skip auth for /health
    if req.uri().path() == "/health" {
        return next.run(req).await;
    }

    // No tokens configured = auth explicitly disabled (the startup checks
    // allow it only with `allow_unauthenticated`).
    let tokens = &auth.tokens;
    if tokens.is_empty() {
        return next.run(req).await;
    }

    let auth_header = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok());

    if let Some(header) = auth_header {
        let token = extract_bearer_token(header).unwrap_or(header).trim();
        if tokens
            .iter()
            .any(|expected| fcp_core::secret::constant_time_eq(expected, token))
        {
            return next.run(req).await;
        }
    }

    (
        StatusCode::UNAUTHORIZED,
        "Invalid or missing authentication token",
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Provider config builder
// ---------------------------------------------------------------------------

fn build_provider_config(
    entry: &config::ProviderEntry,
) -> anyhow::Result<fcp_media::tts::TtsProviderConfig> {
    if entry.name.trim().is_empty() {
        anyhow::bail!("provider name must not be empty");
    }

    match entry.provider_type.as_str() {
        "local" | "kokoro" => Ok(fcp_media::tts::TtsProviderConfig::Local {
            engine: entry.engine.clone().unwrap_or_else(|| "kokoro".to_string()),
            executable_path: entry.python_path.as_ref().map(std::path::PathBuf::from),
            device: Some(entry.device.clone()),
        }),
        "piper" => Ok(fcp_media::tts::TtsProviderConfig::Piper {
            binary: entry.binary.as_ref().map(std::path::PathBuf::from),
            voices_dir: std::path::PathBuf::from(require_non_empty(
                &entry.voices_dir,
                "voices_dir",
                entry,
            )?),
            voice: entry
                .voice
                .clone()
                .unwrap_or_else(|| "en_US-ljspeech-medium".to_string()),
        }),
        "openai" => Ok(fcp_media::tts::TtsProviderConfig::OpenAi {
            api_key: require_non_empty(&entry.api_key, "api_key", entry)?,
            model: entry.model.clone().unwrap_or_else(|| "tts-1".to_string()),
        }),
        "google_cloud" => Ok(fcp_media::tts::TtsProviderConfig::GoogleCloud {
            api_key: require_non_empty(&entry.api_key, "api_key", entry)?,
        }),
        "elevenlabs" => Ok(fcp_media::tts::TtsProviderConfig::ElevenLabs {
            api_key: require_non_empty(&entry.api_key, "api_key", entry)?,
            model_id: entry.model.clone(),
            endpoint: entry.endpoint.clone(),
        }),
        "azure" => Ok(fcp_media::tts::TtsProviderConfig::Azure {
            subscription_key: require_non_empty(&entry.api_key, "api_key", entry)?,
            region: require_non_empty(&entry.region, "region", entry)?,
            endpoint: entry.endpoint.clone(),
        }),
        "aws_polly" => Ok(fcp_media::tts::TtsProviderConfig::AwsPolly {
            region: require_non_empty(&entry.region, "region", entry)?,
            access_key_id: entry.access_key_id.clone(),
            secret_access_key: entry.secret_access_key.clone(),
            engine: entry.engine.clone().unwrap_or_else(|| "neural".to_string()),
            endpoint: entry.endpoint.clone(),
        }),
        other => anyhow::bail!("unsupported provider type '{}'", other),
    }
}

fn require_non_empty(
    value: &Option<String>,
    field_name: &str,
    entry: &config::ProviderEntry,
) -> anyhow::Result<String> {
    match value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(value) => Ok(value.to_string()),
        None => anyhow::bail!(
            "provider '{}' requires a non-empty {}",
            entry.name,
            field_name
        ),
    }
}

fn extract_bearer_token(header_value: &str) -> Option<&str> {
    header_value
        .strip_prefix("Bearer ")
        .or_else(|| header_value.strip_prefix("bearer "))
        .map(str::trim)
}

// ---------------------------------------------------------------------------
// Cluster
// ---------------------------------------------------------------------------

/// This node's membership as `config` says.
#[cfg(feature = "storage-redis")]
fn membership_of(config: &TtsServerConfig) -> fcp_cluster::Membership {
    fcp_cluster::Membership::of(
        config.cluster.enabled,
        config.cluster.heartbeat_interval_secs,
        config.cluster.heartbeat_ttl_secs,
        config.cluster.region.as_deref(),
        config
            .http
            .bind_address
            .parse()
            .unwrap_or_else(|_| "0.0.0.0:8093".parse().unwrap()),
        None,
    )
}

/// Membership, joined or left as `[cluster] enabled` says.
#[cfg(feature = "storage-redis")]
async fn start_cluster(
    config: &TtsServerConfig,
    membership: fcp_settings::client::Settings<fcp_cluster::Membership>,
) {
    use fcp_cluster::{ClusterManager, ClusterMember};
    use std::time::{SystemTime, UNIX_EPOCH};

    let redis_config = fcp_storage_redis::RedisConfig {
        url: config.cluster.redis_url.clone(),
        ..Default::default()
    };
    let redis = match fcp_storage_redis::RedisStorage::new(redis_config).await {
        Ok(r) => r,
        Err(e) => {
            if config.cluster.enabled {
                warn!(error = %e, "Failed to connect to Redis for cluster — running standalone");
            }
            return;
        }
    };

    let member = ClusterMember {
        heartbeat: None,
        node_id: config.service.node_id.clone(),
        node_type: config.service.service_type.clone(),
        http_address: config
            .http
            .bind_address
            .parse()
            .unwrap_or_else(|_| "0.0.0.0:8093".parse().unwrap()),
        sip_address: "0.0.0.0:0".parse().unwrap(),
        sip_tls_address: None,
        capabilities: vec!["tts".to_string(), "synthesis".to_string()],
        active_calls: 0,
        started_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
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

    let cm = ClusterManager::new(redis, member);
    cm.reconfigure((*membership.get()).clone());
    cm.start();
    fcp_settings::client::follow_membership(cm.clone(), membership);
    if config.cluster.enabled {
        info!(
            node_id = %config.service.node_id,
            "Cluster membership registered"
        );
    }
}

// ---------------------------------------------------------------------------
// Tracing
// ---------------------------------------------------------------------------

fn init_tracing(logging: &config::LoggingSection) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, true) {
        eprintln!("logging: {e:#}");
    }
}

// ---------------------------------------------------------------------------
// Shutdown
// ---------------------------------------------------------------------------

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to listen for Ctrl+C");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to listen for SIGTERM")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => info!("Received Ctrl+C, shutting down"),
        _ = terminate => info!("Received SIGTERM, shutting down"),
    }
}

/// A comma-separated list from the environment, as a token list.
/// The command line's and environment's overrides (`FCP_TTS_*`): pins,
/// which win over the store (`docs/CONFIGURATION_IN_DATABASE.md` §2.3).
fn pins(cli: &cli::Cli) -> fcp_settings::delivery::Pins {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("http.bind_address", given(&cli.bind))
        .set(
            "auth.tokens",
            given(&cli.auth_tokens).map(|v| split_tokens(&v)),
        )
        .set("storage.database_url", given(&cli.database_url))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    pins
}

fn split_tokens(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// What the speech state is made with besides the settings.
struct SpeechParts {
    file_config: TtsServerConfig,
    speech: Option<Arc<dyn fcp_core::speech::SpeechSettingsStore>>,
    accounts: Option<Arc<dyn fcp_core::speech::SpeechAccountStore>>,
    usage: Option<Arc<usage::UsageCounter>>,
}

/// The providers and recognizers as `config` and the stored providers have
/// them.
async fn build_state(config: &TtsServerConfig, parts: &SpeechParts) -> Result<Arc<AppState>> {
    // The platform's providers: the stored ones (C9e), and of the file's
    // those no stored one of its purpose names (the file's until they move,
    // drift once they have). Read once: providers are made at startup.
    let stored = match &parts.accounts {
        Some(store) => match store.list_platform_speech_providers().await {
            Ok(rows) => rows,
            Err(e) => {
                warn!(error = %e, "The platform's stored speech providers could not be read; the file's alone");
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    // A server without a database cannot read the stored providers: it
    // makes its file's own, moved or not, rather than none.
    let file_providers = if config.storage.database_url.is_some() {
        config.clone()
    } else {
        let mut own = config.clone();
        own.tts.providers = parts.file_config.tts.providers.clone();
        own.stt.providers = parts.file_config.stt.providers.clone();
        own
    };
    let (tts_providers, stt_providers, stored_stt) = config::with_stored(&file_providers, &stored);
    if tts_providers.is_empty() && stt_providers.is_empty() {
        anyhow::bail!(
            "No speech provider: none stored (Speech › Platform providers) and none under \
             [tts].providers or [stt.providers]"
        );
    }
    if !stored.is_empty() {
        info!(
            stored = stored.len(),
            "Speech providers read from the database"
        );
    }

    // 4. Create TTS providers
    let mut services: HashMap<String, Arc<fcp_media::tts::TtsService>> = HashMap::new();

    for entry in &tts_providers {
        let provider_config = match build_provider_config(entry) {
            Ok(provider_config) => provider_config,
            Err(error) => {
                warn!(
                    provider = %entry.name,
                    error = %error,
                    "Invalid TTS provider configuration — skipping"
                );
                continue;
            }
        };
        let tts_config = fcp_media::tts::TtsConfig {
            provider: provider_config,
            cache_dir: config.tts.cache_dir.clone(),
            cache_max_size_mb: config.tts.cache_max_size_mb,
            default_language: config.tts.default_language.clone(),
            default_voice: config.tts.default_voice.clone(),
        };

        match fcp_media::tts::TtsService::new(tts_config).await {
            Ok(svc) => {
                info!(
                    provider = %entry.name,
                    provider_type = %entry.provider_type,
                    device = %entry.device,
                    "TTS provider initialized"
                );
                services.insert(entry.name.clone(), Arc::new(svc));
            }
            Err(e) => {
                warn!(
                    provider = %entry.name,
                    error = %e,
                    "Failed to initialize TTS provider — skipping"
                );
            }
        }
    }

    if !tts_providers.is_empty() {
        if services.is_empty() {
            anyhow::bail!("No TTS providers initialized");
        }

        if !services.contains_key(&config.tts.default_provider) {
            anyhow::bail!(
                "Default provider '{}' is not available after initialization",
                config.tts.default_provider
            );
        }
    }

    // Speech recognition: every named provider. One of the file's that
    // cannot be made refuses the start — a misconfigured recognizer is not
    // skipped; a stored one is, said in the log, as the API checked it.
    let mut stt = HashMap::new();
    for (name, provider) in &stt_providers {
        let made = fcp_media::stt::SttService::new(fcp_media::stt::SttConfig {
            provider: provider.clone(),
            language: config.stt.language.clone(),
        })
        .await
        .with_context(|| format!("speech provider '{name}'"));
        let service = match made {
            Ok(service) => service,
            Err(e) if stored_stt.contains(name) => {
                warn!(provider = %name, error = %format!("{e:#}"), "A stored speech provider could not be made — skipping");
                continue;
            }
            Err(e) => return Err(e),
        };
        info!(provider = %name, kind = %service.provider_name(), "speech provider initialized");
        stt.insert(name.clone(), Arc::new(service));
    }

    if let Some(name) = &config.stt.default_provider {
        if !stt.contains_key(name) {
            warn!(provider = %name, "[stt] default_provider names no recognizer this server made, stored or the file's");
        }
    }
    Ok(Arc::new(AppState {
        default_provider: config.tts.default_provider.clone(),
        services,
        stt,
        stt_default: config
            .stt
            .default_provider
            .clone()
            .or_else(|| stt_providers.keys().next().cloned()),
        config: config.clone(),
        speech: parts.speech.clone(),
        speech_cache: Default::default(),
        accounts: parts.accounts.clone(),
        account_services: Default::default(),
        account_recognizers: Default::default(),
        held_back: Default::default(),
        usage: parts.usage.clone(),
    }))
}

/// The routes over `app_state`. `[auth]` is read per request (live).
fn build_router(
    app_state: Arc<AppState>,
    auth: fcp_settings::client::Settings<fcp_settings::tts::AuthSection>,
) -> Router {
    Router::new()
        // Unprotected
        .route("/health", get(routes::health))
        // Protected
        .route("/v1/synthesize", post(routes::synthesize))
        .route("/v1/voices", get(routes::list_voices))
        .route("/v1/providers", get(routes::list_providers))
        .route("/v1/cache/stats", get(routes::cache_stats))
        .route("/v1/cache", delete(routes::clear_cache))
        .route(
            "/v1/transcribe",
            // A recording of up to half an hour at 16 kHz.
            post(transcribe::transcribe).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/v1/transcribe/stream", get(transcribe::transcribe_stream))
        .layer(middleware::from_fn(move |req, next| {
            let auth = auth.get();
            require_api_token(auth, req, next)
        }))
        .layer(CorsLayer::permissive())
        .with_state(app_state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider_entry(provider_type: &str) -> config::ProviderEntry {
        config::ProviderEntry {
            name: "primary".to_string(),
            provider_type: provider_type.to_string(),
            engine: Some("kokoro".to_string()),
            python_path: Some("python3".to_string()),
            api_key: Some("test-key".to_string()),
            model: Some("tts-1".to_string()),
            device: "cuda:0".to_string(),
            binary: None,
            voices_dir: None,
            voice: None,
            region: None,
            access_key_id: None,
            secret_access_key: None,
            endpoint: None,
        }
    }

    #[test]
    fn test_build_provider_config_rejects_missing_api_key() {
        let mut entry = provider_entry("openai");
        entry.api_key = Some("   ".to_string());

        let error = build_provider_config(&entry).unwrap_err();
        assert!(error.to_string().contains("requires a non-empty api_key"));
    }

    #[test]
    fn test_build_provider_config_passes_device_to_local_provider() {
        let provider = build_provider_config(&provider_entry("local")).unwrap();

        match provider {
            fcp_media::tts::TtsProviderConfig::Local { device, .. } => {
                assert_eq!(device.as_deref(), Some("cuda:0"));
            }
            other => panic!("unexpected provider config: {:?}", other),
        }
    }

    #[test]
    fn test_extract_bearer_token_accepts_common_forms() {
        assert_eq!(extract_bearer_token("Bearer token-1"), Some("token-1"));
        assert_eq!(extract_bearer_token("bearer token-2"), Some("token-2"));
        assert_eq!(extract_bearer_token("token-3"), None);
    }

    #[test]
    fn test_constant_time_compare_requires_exact_match() {
        assert!(fcp_core::secret::constant_time_eq("secret", "secret"));
        assert!(!fcp_core::secret::constant_time_eq("secret", "Secret"));
        assert!(!fcp_core::secret::constant_time_eq("secret", "secret-2"));
    }
}
