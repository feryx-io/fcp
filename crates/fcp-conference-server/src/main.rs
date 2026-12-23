//! fcp-conference-server — Standalone multi-party audio conference bridge.
//!
//! Accepts SIP INVITEs for configured meeting room numbers, authenticates
//! participants via PIN, mixes audio using forge-conference, and provides
//! a REST API for meeting management and runtime conference control.
//!
//! Key differences from fcp-voicemail-server:
//! - Uses ConferenceCallHandler instead of FlowCallHandler
//! - Creates ConferenceBridge (forge-conference) for multi-party audio mixing
//! - REST API manages persistent Meeting configs + runtime conference operations
//! - No flow engine — conference calls are multi-party, not sequential single-call flows

use crate::rooms::RoomKey;
use anyhow::{Context, Result};
use clap::Parser;
use fcp_events::{EventFilter, EventSubscriber, InMemoryEventBus};
use fcp_media::{BackendType, MediaConfig};
use fcp_sbc_core::{
    CpsChecker, NoCpsLimit, TrunkCredentialProvider, TrunkHealthMonitor, TrunkRegistrar,
    TrunkRouter,
};
use fcp_sip::prelude::*;
use fcp_sip::service::{DialogService, SubscriptionService, TransactionService};
use fcp_sip::transport::ConnectionPool;
use forge_conference::ConferenceBridge;
use forge_core::{AudioCodec as ForgeAudioCodec, AudioFormat};
use forge_mixer::MixerOptions;
use forge_rtp::{PortPool, PortPoolConfig};
use sip_observe::{set_transport_metrics, TracingTransportMetrics};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tracing::{info, warn};

mod audio_bridge;
mod bfcp;
mod cli;
mod conference_handler;
mod control;
mod drain;
mod feedback;
mod health;
mod migration;
mod rooms;
mod roster;
mod storage;
mod trunk_forwarding;
mod trunks;
mod video_bridge;
mod video_capacity;

use cli::Cli;
use conference_handler::ConferenceCallHandler;
use config::ConferenceServerConfig;
use fcp_conference_server::{config, recording};

/// The node's video budget as cluster membership carries it.
#[cfg(feature = "storage-redis")]
fn cluster_budget(b: &video_capacity::DeviceBudget) -> fcp_cluster::VideoDeviceBudget {
    use video_capacity::Engine;
    let engine = |e: Engine| {
        b.engines
            .as_ref()
            .and_then(|es| es.iter().find(|(x, _, _)| *x == e))
            .map(|(_, left, total)| fcp_cluster::EngineBudget {
                left: *left,
                total: *total,
            })
    };
    fcp_cluster::VideoDeviceBudget {
        device: b.device.clone(),
        codecs: b.codecs.clone(),
        left: b.left,
        total: b.total,
        engines: match (
            engine(Engine::Encode),
            engine(Engine::Decode),
            engine(Engine::Compose),
        ) {
            (Some(encode), Some(decode), Some(compose)) => Some(fcp_cluster::VideoEngines {
                encode,
                decode,
                compose,
            }),
            _ => None,
        },
        egress: b.egress.map(|(left, total)| fcp_cluster::VideoEgress {
            left_kbps: left,
            total_kbps: total,
        }),
    }
}

/// Price a GPU by saturation when this build can, the phase 0 table
/// otherwise (a device only opens with `video-hwaccel`, so the second
/// arm is for a build that has none).
#[cfg(feature = "video-hwaccel")]
fn device_benchmark(
    backend: &forge_conference::video::VideoBackend,
    encodes: &[forge_core::VideoCodec],
    decodes: &[forge_core::VideoCodec],
    seconds: u64,
) -> video_capacity::CostTable {
    video_capacity::self_benchmark_device(
        backend,
        encodes,
        decodes,
        seconds,
        video_capacity::CostTable::phase0(),
    )
}

#[cfg(not(feature = "video-hwaccel"))]
fn device_benchmark(
    backend: &forge_conference::video::VideoBackend,
    _encodes: &[forge_core::VideoCodec],
    _decodes: &[forge_core::VideoCodec],
    _seconds: u64,
) -> video_capacity::CostTable {
    warn!(device = %backend.device, "no device benchmark in this build; using the phase 0 cost table");
    video_capacity::CostTable::phase0()
}

fn main() -> Result<()> {
    // Secrets named in a secret manager, in the environment's place
    // before anything reads it (docs/KEY_MANAGEMENT.md §3.4).
    fcp_crypto::secrets::startup();
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    // 1. Parse CLI arguments
    let cli = Cli::parse();

    // 2. The file, the pins, and the settings delivered by the admin
    // (`docs/CONFIGURATION_IN_DATABASE.md` §2.3–§2.7, C7).
    let (config_path, file_text) = fcp_core::config::check_stage(
        fcp_settings::read_file(cli.config.as_deref(), "fcp-conference-server.toml"),
        cli.check_config,
    )?;
    let pins = fcp_core::config::check_stage(pins(&cli), cli.check_config)?;
    let (file_config, options) = fcp_settings::client::prepare::<ConferenceServerConfig>(
        "conference",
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
        return fcp_settings::client::check_config::<ConferenceServerConfig>(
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
        init_tracing(&logging);
    }

    let settings = fcp_settings::client::SettingsClient::<ConferenceServerConfig>::start(
        options,
        config::validate_config,
    )
    .await?;
    // What this process starts on. Live settings reach what holds them
    // through `settings` (`apply_live`); restart-only ones stay as they are
    // here until the next start.
    let mut config: ConferenceServerConfig = (*settings.current()).clone();

    // Auto-detect local IP if not explicitly configured and bind is 0.0.0.0
    if config.sip.local_ip.is_none() {
        let bind_unspecified = config
            .sip
            .udp_bind
            .parse::<std::net::SocketAddr>()
            .map(|a| a.ip().is_unspecified())
            .unwrap_or(true);
        if bind_unspecified {
            if let Some(detected_ip) = auto_detect_local_ip() {
                config.sip.local_ip = Some(detected_ip.clone());
                if config.media.public_ip.is_none() {
                    config.media.public_ip = Some(detected_ip);
                }
            }
        }
    }

    // On a cloud VM whose public address is NAT at the edge, services on
    // this host cannot reach one another by it (`fcp_sip::self_reach`);
    // the dispatcher then gives them the local address (`fcp_sip::sibling`).
    let unreachable_ip = match config.media.public_ip.as_deref() {
        Some(ip) => fcp_sip::self_reach::warn_if_unreachable(ip, "fcp-conference-server").await,
        None => None,
    };

    info!(
        version = env!("CARGO_PKG_VERSION"),
        node_id = %config.service.node_id,
        "fcp-conference starting"
    );

    if let Some(ref ip) = config.sip.local_ip {
        info!(
            local_ip = %ip,
            source = if cli.public_ip.as_ref().is_some_and(|p| !p.is_empty()) { "PUBLIC_IP env" } else { "auto-detected" },
            "Using local IP for SIP signaling and media"
        );
    }

    // Set up observability
    if !set_transport_metrics(Arc::new(TracingTransportMetrics)) {
        warn!("transport metrics already configured");
    }

    // 4. Initialize storage
    let storage_result = storage::initialize_storage(&config.storage).await?;
    let replica_health = storage_result.replica.clone();
    let dyn_storage = storage_result.dyn_storage;

    // 4c. Seed default conference prompts into the Prompt store.
    //     These are TTS-backed prompts that users can see and re-synthesize
    //     in the Audio Prompts page. The actual WAV files are generated
    //     when the admin calls POST /prompts/{id}/synthesize (Kokoro TTS).
    //     System prompts: the platform's, for every tenant's rooms.
    if let Some(prompt_store) = dyn_storage.prompt_store() {
        let default_prompts = vec![
            (
                "conf_pin_prompt",
                "Conference PIN Prompt",
                "Please enter your conference pin, followed by the pound key.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_invalid_pin",
                "Conference Invalid PIN",
                "Invalid pin. Please try again.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_wait_announcement",
                "Conference Wait for Moderator Announcement",
                "Please wait. The conference will begin when the moderator joins.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_welcome",
                "Conference Welcome",
                "You have joined the conference.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_dialout_greeting",
                "Conference Dial-Out Greeting",
                "Please hold while we connect you to the conference.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_join_tone",
                "Conference Join Tone (generated beep)",
                "",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_exit_tone",
                "Conference Exit Tone (generated beep)",
                "",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_muted",
                "Conference Muted Notification",
                "Muted.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_unmuted",
                "Conference Unmuted Notification",
                "Unmuted.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_locked",
                "Conference Locked Notification",
                "Conference locked.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_ending",
                "Conference Ending Notification",
                "The moderator has ended this conference. Goodbye.",
                fcp_core::prompt::PromptCategory::System,
            ),
            (
                "conf_unlocked",
                "Conference Unlocked Notification",
                "Conference unlocked.",
                fcp_core::prompt::PromptCategory::System,
            ),
        ];
        for (name, description, tts_text, category) in default_prompts {
            match prompt_store
                .get_prompt_by_name_and_language(None, name, "en-US")
                .await
            {
                Ok(Some(_)) => {
                    // Already exists, don't overwrite user edits
                }
                Ok(None) => {
                    let mut prompt =
                        fcp_core::prompt::Prompt::system_tts(name, category, "en-US", tts_text);
                    prompt.description = Some(description.to_string());
                    prompt.tts_voice = Some("af_heart".to_string());
                    if let Err(e) = prompt_store.put_prompt(prompt).await {
                        warn!(name, error = %e, "Failed to seed conference prompt");
                    } else {
                        info!(name, "Seeded default conference prompt");
                    }
                }
                Err(e) => {
                    warn!(name, error = %e, "Failed to check for existing prompt");
                }
            }
        }
    }

    // 5. Create SIP components
    let dialog_manager = DialogManager::new();
    let subscription_manager = SubscriptionManager::new();

    // 6. Create shared TCP connection pool
    let tcp_pool = Arc::new(ConnectionPool::new());
    let (client_tx, client_rx) = tokio::sync::mpsc::channel(1024);
    tcp_pool.set_inbound_tx(client_tx.clone()).await;

    // 7. Create transport dispatcher. Responses arriving on the
    // connections it opens — an INVITE sent over TLS answered on the same
    // stream, as an inter-node conference trunk's is — must reach the
    // inbound pipeline too; the dispatcher wires its TLS pool as well as
    // the shared TCP one.
    let dispatcher = create_transport_dispatcher(
        &config,
        Arc::clone(&tcp_pool),
        settings.section(|c: &ConferenceServerConfig| c.sip.clone()),
    )
    .await?;
    if let Some(ip) = unreachable_ip {
        dispatcher.advertise_to_siblings(ip);
    }
    dispatcher.set_inbound_tx(client_tx).await;

    // 8. Create transaction manager with shared pool
    let transaction_manager = TransactionManager::new_with_pool(dispatcher.clone(), tcp_pool);

    // 9. Create services
    let transaction_service = TransactionService::new(transaction_manager);
    let dialog_service = DialogService::new(dialog_manager);
    let _subscription_service = SubscriptionService::new(subscription_manager);

    let transaction_manager_ref = Arc::clone(transaction_service.manager());
    let dialog_manager_ref = Arc::clone(dialog_service.manager());

    // 10. The trunks this node routes by: the platform's, kept in the
    // database for its kind (its file's `[[trunks]]` on its file alone,
    // `docs/CONFIGURATION_IN_DATABASE.md` C9a), and every tenant's, read
    // and kept current below. The UAC answers a carrier's 401/407 from the
    // platform's as they are then.
    let trunk_set = Arc::new(
        fcp_sbc_core::TrunkSet::platform_only(config.trunks.clone()).for_node_kind("conference"),
    );
    let trunk_cred_provider: Option<Arc<TrunkCredentialProvider>> = Some(Arc::new(
        TrunkCredentialProvider::following(Arc::clone(&trunk_set)),
    ));

    // 11. Create UAC for outbound calls
    let uac = create_uac(
        &config,
        Arc::clone(&transaction_manager_ref),
        Arc::clone(&dialog_manager_ref),
        dispatcher,
        trunk_cred_provider,
    )
    .await?;

    // 12. Create event bus
    let event_bus = Arc::new(InMemoryEventBus::new());
    info!("Event bus initialized (in-memory)");

    // Initialize Redis storage (if configured)
    #[cfg(feature = "storage-redis")]
    let redis_storage = if let Some(ref url) = config.storage.redis_url {
        match fcp_storage_redis::RedisStorage::new(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        })
        .await
        {
            Ok(rs) => Some(rs),
            Err(e) => {
                warn!(error = %e, "Failed to connect to Redis; cluster disabled");
                None
            }
        }
    } else {
        None
    };

    // Video: the codec registry (native bindings behind the `video-*`
    // features, the raw test codec otherwise) and the codec thread pool
    // every room shares. Decode, compose and encode run there, never on
    // the async runtime.
    let codec_threads = config
        .conference
        .video_codec_threads
        .unwrap_or_else(forge_conference::video::CodecPool::default_size);
    let pool = forge_conference::video::CodecPool::new(codec_threads);
    // Where the rooms run (design §15.7): the host, or a GPU named by
    // `conference.video_device` that this build can open. A device that
    // does not open leaves the node on the host, loudly.
    let video_device = forge_video::frame::MediaDevice::parse(&config.conference.video_device)
        .unwrap_or(forge_video::frame::MediaDevice::Host);
    let video_backend = if video_device.is_host() {
        forge_conference::video::VideoBackend::new(forge_video_codecs::default_registry(), pool)
    } else {
        let mut registry = forge_video_codecs::default_registry();
        match forge_video_codecs::open_device(&mut registry, &video_device) {
            Some(hw) => forge_conference::video::VideoBackend::on_device(registry, pool, hw),
            None => {
                warn!(
                    device = %video_device,
                    hwaccel = cfg!(feature = "video-hwaccel"),
                    "conference.video_device did not open; video runs on the host"
                );
                forge_conference::video::VideoBackend::new(registry, pool)
            }
        }
    };
    let node_codecs =
        video_bridge::node_codecs(&video_backend, config.conference.video_native_codecs_only);
    info!(
        device = %video_backend.device,
        threads = codec_threads,
        native_backends = ?forge_video_codecs::enabled_backends(),
        native_only = config.conference.video_native_codecs_only,
        usable = ?node_codecs.usable.iter().map(|c| c.sdp_name()).collect::<Vec<_>>(),
        "Video codec pool ready"
    );

    // Video capacity (design §9.3, §15.7): price this node's codecs on
    // each device before the first heartbeat advertises the budgets —
    // the host by running each codec on its pool, a GPU by saturating
    // its engines. Blocking work, off the runtime.
    let video_capacity = {
        let seconds = config.conference.video_benchmark_seconds;
        let headroom = config.conference.video_budget_headroom;
        let backend = video_backend.clone();
        let codecs = node_codecs.clone();
        let devices = tokio::task::spawn_blocking(move || {
            let mut devices = Vec::new();
            for d in &codecs.devices {
                let table = if d.device.is_host() {
                    let both: Vec<_> = d.encodes.iter().chain(d.decodes.iter()).copied().fold(
                        Vec::new(),
                        |mut v, c| {
                            if !v.contains(&c) {
                                v.push(c);
                            }
                            v
                        },
                    );
                    video_capacity::self_benchmark(
                        &backend,
                        &both,
                        seconds,
                        video_capacity::CostTable::phase0(),
                    )
                } else {
                    device_benchmark(&backend, &d.encodes, &d.decodes, seconds)
                };
                let total = if d.device.is_host() {
                    video_capacity::DeviceCapacity::host_total(codec_threads, headroom)
                } else {
                    video_capacity::DeviceCapacity::device_total(headroom)
                };
                devices.push(video_capacity::DeviceCapacity::new(
                    d.device.clone(),
                    d.encodes.clone(),
                    d.decodes.clone(),
                    table,
                    total,
                ));
            }
            devices
        })
        .await
        .unwrap_or_else(|e| {
            warn!(error = %e, "Video self-benchmark panicked; using the phase 0 cost table");
            node_codecs
                .devices
                .iter()
                .map(|d| {
                    video_capacity::DeviceCapacity::new(
                        d.device.clone(),
                        d.encodes.clone(),
                        d.decodes.clone(),
                        video_capacity::CostTable::phase0(),
                        if d.device.is_host() {
                            video_capacity::DeviceCapacity::host_total(codec_threads, headroom)
                        } else {
                            video_capacity::DeviceCapacity::device_total(headroom)
                        },
                    )
                })
                .collect()
        });
        let capacity = Arc::new(
            video_capacity::VideoCapacity::new(video_backend.device.clone(), devices)
                .with_egress_mbps(config.conference.video_egress_mbps),
        );
        for b in capacity.budgets() {
            info!(
                device = %b.device,
                total_units = b.total,
                encodes = ?b.codecs,
                "Video budget ready"
            );
        }
        info!(
            egress_mbps = config.conference.video_egress_mbps,
            "Video egress budget ready"
        );
        capacity
    };
    // Membership as the settings say now (`docs/LIVE_SETTINGS.md` L5): its
    // heartbeat, region and addresses taken by its next beat.
    #[cfg(feature = "storage-redis")]
    let membership = settings.section(|c: &ConferenceServerConfig| {
        fcp_cluster::Membership::of(
            c.cluster.enabled,
            c.cluster.heartbeat_interval_secs,
            c.cluster.heartbeat_ttl_secs,
            c.cluster.region.as_deref(),
            c.advertised_http_address(),
            None,
        )
    });

    // Start cluster membership (if configured)
    #[cfg(feature = "storage-redis")]
    let _cluster_manager = if config.cluster.enabled {
        if let Some(ref redis) = redis_storage {
            let member = fcp_cluster::ClusterMember {
                heartbeat: None,
                node_id: config.service.node_id.clone(),
                node_type: config.service.service_type.clone(),
                http_address: config.advertised_http_address(),
                sip_address: config.sip.advertised_address(),
                sip_tls_address: config.sip.advertised_tls_address(),
                capabilities: vec![
                    "conference".to_string(),
                    "audio_mixing".to_string(),
                    "video_mixing".to_string(),
                ],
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
                video_budget: video_capacity
                    .budgets()
                    .iter()
                    .map(cluster_budget)
                    .collect(),
                registering_trunks: Vec::new(),
                view: None,
            };
            let cm = fcp_cluster::ClusterManager::new(redis.clone(), member)
                .with_event_publisher(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>)
                // Whether a node that has lost the cluster still reaches
                // its database (docs/MULTI_REGION_FOLLOWUPS.md §2.3).
                .with_database_probe(fcp_cluster::tenant_probe(
                    Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>,
                    config.service.default_tenant_id,
                ));
            cm.reconfigure((*membership.get()).clone());
            let _handle = cm.start();
            fcp_settings::client::follow_membership(cm.clone(), membership.clone());
            info!("Cluster membership started");
            Some((
                Arc::new(cm),
                fcp_cluster::ConferenceRegistry::new(redis.clone(), config.service.node_id.clone()),
            ))
        } else {
            warn!("cluster.enabled = true but redis_url is not set; cluster disabled");
            None
        }
    } else {
        None
    };

    // 13. Trunk infrastructure (optional)
    //
    // The node routes by its own `[[trunks]]` — the platform's — and by every
    // tenant's, read from the database and kept current as they change
    // (`docs/TENANT_TRUNKS.md` §4). Either may be empty at startup and filled
    // later, so the provider always exists.
    let trunk_shutdown_tx: Option<tokio::sync::watch::Sender<bool>>;
    let outbound_route_provider: Option<Arc<dyn fcp_sip::OutboundRouteProvider>> = {
        let health = Arc::new(TrunkHealthMonitor::new(&config.trunks));
        let cps: Arc<dyn CpsChecker> = Arc::new(NoCpsLimit);
        // This node never releases a call it counted on a trunk, so it
        // counts none rather than filling the trunk's channels for good.
        let router = Arc::new(
            TrunkRouter::with_trunk_set(Arc::clone(&trunk_set), Arc::clone(&health), cps)
                .without_call_counting(),
        );

        // Read the tenants' trunks now, and again whenever they change
        fcp_sbc_core::spawn_trunk_refresh(
            Arc::clone(&trunk_set),
            Arc::clone(&dyn_storage),
            Arc::clone(&health),
            Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventSubscriber>),
            fcp_sbc_core::trunk_refresh::REFRESH_INTERVAL,
        )
        .await;

        // Every trunk the node routes by, the tenants' included, has the
        // health the call managers find, read from the cluster's Redis;
        // without it, the node probes them itself (#336).
        #[cfg(feature = "storage-redis")]
        let trunk_views = redis_storage.as_ref().map(|redis| {
            Arc::new(fcp_cluster::TrunkRegistry::new(
                redis.clone(),
                config.service.node_id.clone(),
            )) as Arc<dyn fcp_sbc_core::TrunkViews>
        });
        #[cfg(not(feature = "storage-redis"))]
        let trunk_views: Option<Arc<dyn fcp_sbc_core::TrunkViews>> = None;
        fcp_sbc_core::watch_trunk_health(
            Arc::clone(&health),
            Arc::clone(&trunk_set),
            Arc::clone(&uac),
            fcp_sbc_core::HealthAnnouncer::new(
                Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
                config.service.node_id.clone(),
            ),
            trunk_views,
        );

        // Keep the REGISTER bindings of every registering trunk this node
        // routes by — its own and the tenants' — one node to a trunk
        // (`docs/TENANT_TRUNKS.md` §8). The task runs whatever the node
        // starts with: a tenant's trunk arrives after startup.
        let trunk_registrar = Arc::new(TrunkRegistrar::new());
        {
            let (tx, rx) = tokio::sync::watch::channel(false);
            let ownership: Arc<dyn fcp_sbc_core::TrunkOwnership> =
                match _cluster_manager.as_ref().map(|(cm, _)| cm) {
                    Some(cm) => Arc::new(fcp_sbc_core::ClusterOwnership::new(Arc::clone(cm))),
                    None => Arc::new(fcp_sbc_core::AloneOnThisNode),
                };
            tokio::spawn(fcp_sbc_core::run_trunk_registration(
                fcp_sbc_core::TrunkRegistrationContext {
                    registrar: Arc::clone(&trunk_registrar),
                    trunks: Arc::clone(&trunk_set),
                    health: Arc::clone(&health),
                    uac: Arc::clone(&uac),
                    ownership,
                    events: Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>),
                    node_id: config.service.node_id.clone(),
                    registers_link: false,
                },
                rx,
            ));
            trunk_shutdown_tx = Some(tx);
        }

        info!(
            platform_trunks = trunk_set.platform().len(),
            tenants_with_trunks = trunk_set.tenant_count(),
            "Trunk routing enabled"
        );
        Some(router as Arc<dyn fcp_sip::OutboundRouteProvider>)
    };

    // 14. Create media manager (kept for potential future use, but not wired
    //     into the SIP handler — the conference room handles RTP directly)
    let _media_manager = create_media_manager(&config).await?;

    // 15. Create CallManager for B2BUA call tracking
    let mut call_manager_inner = fcp_sip::CallManager::with_storage_and_events(
        Arc::clone(&dyn_storage),
        Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
    );
    call_manager_inner.set_node_id(&config.service.node_id);
    let region = config
        .cluster
        .region
        .clone()
        .or_else(|| std::env::var("FCP_REGION").ok());
    call_manager_inner.set_region(region.clone());

    // 15b. The CDR pipeline's node side (docs/CDR_PIPELINE.md): each
    // participant's leg record spools here and ships to the in-process
    // processor, or with `[cdr] sink = "stream"` to the Redis stream.
    let cdr_writer = {
        let billing = call_manager_inner
            .billing()
            .cloned()
            .context("call manager has no billing engine")?;
        let processor = Arc::new(fcp_sip::CallManager::processor(
            &dyn_storage,
            &billing,
            Some(Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>),
        ));
        #[cfg(feature = "storage-redis")]
        let stream: Option<Arc<dyn fcp_cdr::sink::Sink>> = redis_storage.as_ref().map(|redis| {
            Arc::new(fcp_storage_redis::cdr_stream::RedisCdrStream::new(
                redis.clone(),
                config.service.node_id.clone(),
                Duration::from_secs(24 * 3600),
            )) as Arc<dyn fcp_cdr::sink::Sink>
        });
        #[cfg(not(feature = "storage-redis"))]
        let stream: Option<Arc<dyn fcp_cdr::sink::Sink>> = None;
        fcp_cdr::start_node(&config.cdr, Some(processor), stream)
            .context("Failed to start the CDR spool")?
    };
    call_manager_inner.set_cdr_writer(cdr_writer.clone());
    // `[cdr]` is live (`docs/LIVE_SETTINGS.md` L2).
    fcp_settings::client::follow_cdr(
        settings.section(|c: &ConferenceServerConfig| c.cdr.clone()),
        cdr_writer.clone(),
    );
    let call_manager = Arc::new(call_manager_inner);

    // 16. Create RTP port pool for conference participants
    let port_pool = Arc::new(PortPool::new(
        PortPoolConfig::new(config.media.rtp_port_start, config.media.rtp_port_end)
            .context("Invalid RTP port range")?,
    ));
    // New calls take ports from `[media] rtp_port_start`..`rtp_port_end`
    // as they are now (`docs/LIVE_SETTINGS.md` L5).
    fcp_settings::client::follow_rtp_range(
        settings
            .section(|c: &ConferenceServerConfig| (c.media.rtp_port_start, c.media.rtp_port_end)),
        {
            let pools: Vec<_> = std::iter::once(Arc::clone(&port_pool))
                .chain(_media_manager.port_pool())
                .collect();
            move |start, end| {
                let pools = pools.clone();
                async move { fcp_settings::client::set_pool_range(&pools, start, end).await }
            }
        },
    );

    // 17. Create ConferenceBridge + ConferenceCallHandler
    // Use config sample_rate for the mixer (8kHz for G.711, 16kHz for G.722 wideband)
    let audio_format = AudioFormat::new(config.conference.sample_rate, 1, ForgeAudioCodec::PCM);
    // Frame-clock mixing: one clock per room takes a frame from every
    // participant per tick, and every reader (each participant's N-1 mix,
    // the recorder, an AI tap, each inter-node trunk's send-mix) sees that
    // same frame without consuming it from the others.
    let mixer_options = MixerOptions {
        frame_clock: true,
        ..MixerOptions::default()
    };
    // Rooms by tenant and number: two tenants' 8801 are two mixes.
    let bridge = Arc::new(crate::rooms::RoomBridge::new(Arc::new(
        ConferenceBridge::new(audio_format, config.conference.frame_size, mixer_options)
            .context("Failed to create ConferenceBridge")?,
    )));
    // Rooms made from now on mix at `[conference] sample_rate` and
    // `frame_size` as they are now; rooms open keep theirs, and each
    // participant is bridged at its room's rate (`docs/LIVE_SETTINGS.md` L5).
    {
        let bridge = Arc::clone(&bridge);
        let mut format = settings.section(|c: &ConferenceServerConfig| {
            (c.conference.sample_rate, c.conference.frame_size)
        });
        tokio::spawn(async move {
            while format.changed().await.is_ok() {
                let (rate, frame_size) = *format.get();
                bridge.set_room_format(AudioFormat::new(rate, 1, ForgeAudioCodec::PCM), frame_size);
                info!(rate, frame_size, "Rooms made from now on mix at this rate");
            }
        });
    }

    let local_uri = create_local_uri(&config)?;
    let local_addr = config
        .sip
        .local_ip
        .clone()
        .or_else(|| config.media.public_ip.clone())
        .unwrap_or_else(|| derive_local_ip(&config.sip.udp_bind));

    // Ensure recordings directory exists
    if let Err(e) = std::fs::create_dir_all(&config.conference.recordings_dir) {
        warn!(
            path = %config.conference.recordings_dir,
            error = %e,
            "Failed to create recordings directory"
        );
    } else {
        info!(path = %config.conference.recordings_dir, "Recordings directory ready");
    }

    // Ensure announcements directory exists (#24)
    if let Err(e) = std::fs::create_dir_all(&config.conference.announcements_dir) {
        warn!(
            path = %config.conference.announcements_dir,
            error = %e,
            "Failed to create announcements directory"
        );
    } else {
        info!(path = %config.conference.announcements_dir, "Announcements directory ready");
    }

    match config.conference.join_secret.as_deref() {
        Some(secret) if !secret.is_empty() => {
            info!("Browser join tokens enabled (conference.join_secret set)");
        }
        _ => {
            warn!(
                "Browser join tokens disabled: set conference.join_secret (the same value as \
                 the admin API's [conference] join_secret) so the WebRTC gateway's joins are \
                 admitted without a PIN"
            );
        }
    }

    let mut conference_handler = ConferenceCallHandler::new(
        Arc::clone(&bridge),
        Arc::clone(&dyn_storage),
        config.service.default_tenant_id,
        config.conference.clone(),
        local_uri.as_str().to_string(),
        local_addr.clone(),
        Arc::clone(&port_pool),
        Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
        Arc::clone(&uac),
        config.ai.clone(),
        config.service.node_id.clone(),
    );
    conference_handler.set_trusted_edges(fcp_sip::emergency::TrustedEdges::parse(
        &config.sip.trusted_edges,
    )?);
    conference_handler.set_video_backend(video_backend);
    conference_handler.set_cdr(cdr_writer, region);
    conference_handler.set_video_capacity(Arc::clone(&video_capacity));
    if config.conference.rtmp.enabled && !cfg!(feature = "rtmp") {
        warn!("[conference.rtmp] enabled is set, but this build cannot push RTMP (feature `rtmp`): webinars will not be pushed");
    }
    conference_handler.set_hls_bucket(hls_bucket(&config.conference.hls)?);

    // Initialize TTS service if configured (supports local/Kokoro + cloud
    // providers); made again when `[tts]` changes (`apply_live`).
    let tts_service: Option<Arc<fcp_media::TtsService>> = match build_tts(&config.tts).await {
        Ok(tts) => {
            if let Some(tts) = &tts {
                info!(provider = %config.tts.provider, "TTS service initialized");
                conference_handler.set_tts_service(Arc::clone(tts));
            }
            tts
        }
        Err(e) => {
            warn!(error = %e, "TTS init failed");
            None
        }
    };

    // Auto-synthesize any conference prompts that are missing audio files.
    // This runs once at startup so callers hear prompts on the first call.
    if let (Some(ref tts), Some(prompt_store)) = (&tts_service, dyn_storage.prompt_store()) {
        let prompts_dir = std::path::PathBuf::from(&config.tts.cache_dir);
        let _ = tokio::fs::create_dir_all(&prompts_dir).await;
        for name in &[
            "conf_pin_prompt",
            "conf_invalid_pin",
            "conf_wait_announcement",
            "conf_welcome",
            "conf_dialout_greeting",
            "conf_join_tone",
            "conf_exit_tone",
            "conf_muted",
            "conf_unmuted",
            "conf_locked",
            "conf_unlocked",
            "conf_ending",
        ] {
            match prompt_store
                .get_prompt_by_name_and_language(None, name, "en-US")
                .await
            {
                Ok(Some(mut prompt)) if prompt.audio_path.is_none() => {
                    if let Some(ref text) = prompt.tts_text {
                        let voice = prompt.tts_voice.as_deref();
                        match tts.synthesize(text, Some(&prompt.language), voice).await {
                            Ok(cached_path) => {
                                // Copy to permanent location
                                let dest = prompts_dir.join(format!("{}.wav", prompt.id));
                                if let Ok(()) =
                                    tokio::fs::copy(&cached_path, &dest).await.map(|_| ())
                                {
                                    let size = tokio::fs::metadata(&dest)
                                        .await
                                        .map(|m| m.len())
                                        .unwrap_or(0);
                                    prompt.audio_path = Some(dest);
                                    prompt.audio_format = Some("wav".to_string());
                                    prompt.file_size = Some(size);
                                    prompt.updated_at = std::time::SystemTime::now();
                                    let _ = prompt_store.put_prompt(prompt).await;
                                    info!(name, "Auto-synthesized conference prompt");
                                }
                            }
                            Err(e) => warn!(name, error = %e, "Auto-synthesis failed for prompt"),
                        }
                    }
                }
                Ok(Some(_)) => {} // Already has audio
                _ => {}
            }
        }
    }

    // Pre-synthesize welcome message variants so they're cached for instant playback.
    // The TTS cache is keyed by text, so these only need to be synthesized once.
    if let Some(ref tts) = tts_service {
        let welcome_variants = [
            "You have joined the conference. You are the only participant in this conference.",
            "You have joined the conference. There is 1 other participant in the conference.",
            "You have joined the conference. There are 2 other participants in the conference.",
            "You have joined the conference. There are 3 other participants in the conference.",
            "You have joined the conference. There are 4 other participants in the conference.",
            "You have joined the conference. There are 5 other participants in the conference.",
            "You have joined the conference. There are 6 other participants in the conference.",
            "You have joined the conference. There are 7 other participants in the conference.",
            "You have joined the conference. There are 8 other participants in the conference.",
            "You have joined the conference. There are 9 other participants in the conference.",
            "You have joined the conference.",
        ];
        for text in &welcome_variants {
            match tts.synthesize(text, None, None).await {
                Ok(_) => {}
                Err(e) => warn!(error = %e, text, "Failed to pre-synthesize welcome variant"),
            }
        }
        info!(
            "Pre-synthesized {} welcome message variants",
            welcome_variants.len()
        );
    }

    // Load pre-synthesized mute/unmute audio samples for DTMF feedback
    // The system prompts': these sounds are loaded once for every room.
    if let Some(prompt_store) = dyn_storage.prompt_store() {
        for prompt_name in [
            "conf_muted",
            "conf_unmuted",
            "conf_locked",
            "conf_unlocked",
            "conf_ending",
        ] {
            if let Ok(Some(prompt)) = prompt_store.resolve_prompt(None, prompt_name, None).await {
                if let Some(path) = prompt.audio_path {
                    conference_handler
                        .feedback
                        .set_path(prompt_name, path.display().to_string());
                }
            }
        }
        // Loaded now at the rate rooms are made with; another rate when a
        // room at it first wants them.
        let _ = conference_handler
            .feedback
            .at(config.conference.sample_rate);
    }

    // Generate default join/exit tone WAV files (short beeps, not TTS).
    // Join = ascending two-tone (440Hz → 580Hz), Exit = descending (580Hz → 440Hz).
    // Kept, so a `[conference]` changed live without its own sounds gets
    // them again (`docs/CONFIGURATION_IN_DATABASE.md` C7).
    let default_tones: DefaultTones = {
        let tones_dir = std::path::Path::new(&config.tts.cache_dir);
        let _ = std::fs::create_dir_all(tones_dir);
        let sample_rate = config.conference.sample_rate;
        let mut conf_write = conference_handler.conference_config.write();

        let generate_tone = |freqs: &[(f64, f64)], path: &std::path::Path| -> bool {
            // Each segment: (frequency_hz, duration_secs)
            let mut samples: Vec<i16> = Vec::new();
            for &(freq, dur) in freqs {
                let n = (sample_rate as f64 * dur) as usize;
                for i in 0..n {
                    let t = i as f64 / sample_rate as f64;
                    // Apply fade envelope (10ms fade in/out) to avoid clicks
                    let fade_samples = (sample_rate as f64 * 0.01) as usize;
                    let envelope = if i < fade_samples {
                        i as f64 / fade_samples as f64
                    } else if i > n - fade_samples {
                        (n - i) as f64 / fade_samples as f64
                    } else {
                        1.0
                    };
                    let val =
                        (12000.0 * envelope * (2.0 * std::f64::consts::PI * freq * t).sin()) as i16;
                    samples.push(val);
                }
            }
            // Write as WAV
            if let Ok(mut writer) = hound::WavWriter::create(
                path,
                hound::WavSpec {
                    channels: 1,
                    sample_rate,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            ) {
                for s in &samples {
                    let _ = writer.write_sample(*s);
                }
                let _ = writer.finalize();
                true
            } else {
                false
            }
        };

        let join_path = tones_dir.join("conf_join_tone.wav");
        let mut tones = DefaultTones::default();
        // Ascending: 440Hz 100ms → 10ms silence → 580Hz 100ms
        if generate_tone(&[(440.0, 0.1), (0.0, 0.01), (580.0, 0.1)], &join_path) {
            tones.join = Some(join_path.display().to_string());
            info!(path = %join_path.display(), "Generated join tone");
        }

        let exit_path = tones_dir.join("conf_exit_tone.wav");
        // Descending: 580Hz 100ms → 10ms silence → 440Hz 150ms
        if generate_tone(&[(580.0, 0.1), (0.0, 0.01), (440.0, 0.15)], &exit_path) {
            tones.exit = Some(exit_path.display().to_string());
            info!(path = %exit_path.display(), "Generated exit tone");
        }
        tones.fill(&mut conf_write);
        tones
    };

    let conference_handler = Arc::new(conference_handler);
    // The handler's own Arc, for the tasks it spawns (see
    // `ConferenceCallHandler::set_self_ref`).
    conference_handler.set_self_ref();
    // RFC 4575 subscribers kept up to date with their rooms.
    conference_handler.start_rosters();
    // Participant migration off this node when it drains (phase 5):
    // tickets are signed under the cluster secret, so without one the
    // drain hangs callers up as before.
    // `[cluster] secret` and `previous_secrets`, as they are now.
    let cluster_secrets = Arc::new(control::ClusterSecrets::new(
        config.cluster.secret.clone(),
        config.cluster.previous_secrets.clone(),
    ));
    conference_handler.set_migration(
        Arc::clone(&cluster_secrets),
        Duration::from_secs(config.cluster.migration_timeout_secs),
    );

    // What this node accepts, and how it leaves service
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §5, §6). The drain state on
    // the admission controller is the one the handler refuses INVITEs
    // by, so `POST /drain` and SIGTERM mean the same thing and
    // `DELETE /drain` undoes either. Every limit is optional: a node that
    // writes no `[admission]` section keeps none, as it always did.
    let admission = Arc::new(fcp_sbc_core::AdmissionController::new(
        config.admission.resolve(),
    ));
    conference_handler
        .set_admission(Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>);
    #[cfg(feature = "storage-redis")]
    let drain_target = {
        let migration = _cluster_manager
            .as_ref()
            .map(|(cm, registry)| drain::Migration {
                registry: registry.clone(),
                members: Arc::clone(cm.members_map()),
                local_region: fcp_cluster::resolve_region(config.cluster.region.as_deref()),
            });
        let announcer = fcp_sbc_core::ClusterAnnouncer::maybe(
            _cluster_manager.as_ref().map(|(cm, _)| Arc::clone(cm)),
        );
        drain::Callers::new(Arc::clone(&conference_handler)).with_cluster(migration, announcer)
    };
    #[cfg(not(feature = "storage-redis"))]
    let drain_target = drain::Callers::new(Arc::clone(&conference_handler));
    let drain = Arc::new(fcp_sip::drain::Drain::new(
        Arc::clone(&admission) as Arc<dyn fcp_sip::admission::NodeAdmission>,
        Arc::new(drain_target) as Arc<dyn fcp_sip::drain::DrainTarget>,
        Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
        config.service.node_id.clone(),
        config.service.drain_wait_secs,
    ));

    // Say this process is there, member or not (`docs/SERVICES.md`).
    #[cfg(feature = "storage-redis")]
    let beacon = config.storage.redis_url.as_ref().map(|url| {
        let (load, leaving) = (Arc::clone(&drain), Arc::clone(&drain));
        let mut beacon = fcp_cluster::ServiceBeacon::new(
            fcp_cluster::ServiceIdentity::new(&config.service.node_id, "conference")
                .region(fcp_cluster::resolve_region(
                    config.cluster.region.as_deref(),
                ))
                .member(config.cluster.enabled)
                .http(fcp_cluster::advertised_address(
                    config.http.bind_address,
                    config.sip.local_ip.as_deref(),
                ))
                .sip(&config.sip.udp_bind),
        )
        .membership_now({
            let membership = membership.clone();
            move || (*membership.get()).clone()
        })
        // What it writes, measured for its disks (docs/STORAGE_MONITORING.md T1).
        .disks([
            ("recordings_dir", config.conference.recordings_dir.clone()),
            (
                "announcements_dir",
                config.conference.announcements_dir.clone(),
            ),
            ("tts.cache_dir", config.tts.cache_dir.clone()),
            (
                "cdr.spool_dir",
                config
                    .cdr
                    .spool_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            ),
        ])
        .check(fcp_cluster::Check::tenants(
            Arc::clone(&dyn_storage) as Arc<dyn fcp_core::storage::TenantStore>
        ))
        .load(move || {
            let drain = Arc::clone(&load);
            async move {
                std::collections::BTreeMap::from([(
                    "participants".to_string(),
                    drain.carrying().await as u64,
                )])
            }
        })
        .draining(move || leaving.is_draining())
        // The store's version each tick, and what this node applied.
        .settings(settings.beacon());
        if let Some(events) = &config.events.server_url {
            beacon = beacon.check(fcp_cluster::Check::health("events", events));
        }
        let handle = beacon.start(fcp_storage_redis::RedisConfig {
            url: url.clone(),
            ..Default::default()
        });
        drain.set_health(handle.health());
        handle
    });

    // BFCP floor control for SIP room systems (design §15.6, 7e): one
    // address, UDP and TCP, serving every room's floor. Followed
    // (`docs/LIVE_SETTINGS.md` L5): a new address is bound and answered in
    // new calls' SDP; an old one keeps serving the calls answered with it
    // until the node restarts. At startup a bind that fails stops the node,
    // as before; later, it is said on the beacon.
    {
        let floors = conference_handler.bfcp();
        tokio::spawn(supervise_task(
            "bfcp-timers",
            Arc::clone(&floors).serve_ticks(),
        ));
        let mut served = bfcp::Served::new(floors);
        if let Some(bind) = config.conference.bfcp_bind {
            served
                .serve(bind)
                .await
                .with_context(|| format!("Failed to bind BFCP on {bind}"))?;
        }
        let mut wanted = settings.section(|c: &ConferenceServerConfig| c.conference.bfcp_bind);
        tokio::spawn(async move {
            while wanted.changed().await.is_ok() {
                let Some(bind) = *wanted.get() else {
                    info!("BFCP no longer offered to new calls");
                    continue;
                };
                match served.serve(bind).await {
                    Ok(()) => fcp_core::live::report_rebuild("bfcp", None),
                    Err(e) => {
                        tracing::error!(%bind, error = %e, "BFCP could not move");
                        fcp_core::live::report_rebuild("bfcp", Some(format!("{bind}: {e}")));
                    }
                }
            }
        });
    }

    // Re-price the video budget from the rooms every few seconds, so
    // admission works from what runs rather than from stale reservations
    // (in a cluster the registry refresh below does this too, and
    // publishes the result).
    {
        let handler = Arc::clone(&conference_handler);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
            loop {
                interval.tick().await;
                handler.recompute_video_capacity();
            }
        });
    }

    #[allow(unused_mut)]
    let mut cluster_control: Option<Arc<control::ClusterControl>> = None;
    // Filled once cross-node control exists, so the speaker announcer
    // below can be started with it.
    let speaker_interval_ms = config.cluster.speaker_interval_ms;

    // Conference registry: publish this node's per-room participant counts
    // so the call manager can place new participants (and, later, so peer
    // nodes can cascade audio). Event-driven on join/leave plus a periodic
    // refresh that also keeps the Redis TTL alive.
    #[cfg(feature = "storage-redis")]
    if let Some((ref cm, ref registry)) = _cluster_manager {
        // Inter-node trunks (phase 2) need a TLS listener to receive on,
        // the cluster CA to authenticate peers with, and a certificate to
        // present. Without all three this node still places and hosts
        // rooms, but a room spread across nodes would not carry audio
        // between them — so say so loudly.
        let trunk_manager = if config.sip.tls_bind.is_some()
            && config.sip.tls_client_ca_path.is_some()
            && config.sip.tls_client_identity().is_some()
        {
            conference_handler.set_trunk_srtp(config.cluster.trunk_srtp);
            let rtp_timeout = match config.cluster.trunk_rtp_timeout_secs {
                0 => None,
                secs => Some(Duration::from_secs(secs)),
            };
            let manager = Arc::new(trunks::TrunkManager::new(
                config.service.node_id.clone(),
                registry.clone(),
                Arc::clone(cm.members_map()),
                Arc::clone(&conference_handler),
                rtp_timeout,
            ));
            // The trunk settings as they change (`docs/LIVE_SETTINGS.md`
            // L3): the reconcile interval read before each wait, the RTP
            // timeout and SRTP offer for the next pass and the next dial.
            let cluster_now = settings.section(|c: &ConferenceServerConfig| c.cluster.clone());
            let _reconcile = Arc::clone(&manager).spawn_reconcile_loop({
                let cluster_now = cluster_now.clone();
                move || Duration::from_secs(cluster_now.get().trunk_reconcile_interval_secs)
            });
            {
                let (manager, handler, mut cluster_now) = (
                    Arc::clone(&manager),
                    Arc::clone(&conference_handler),
                    cluster_now,
                );
                tokio::spawn(async move {
                    while cluster_now.changed().await.is_ok() {
                        let c = cluster_now.get();
                        manager.set_rtp_timeout(match c.trunk_rtp_timeout_secs {
                            0 => None,
                            secs => Some(Duration::from_secs(secs)),
                        });
                        handler.set_trunk_srtp(c.trunk_srtp);
                    }
                });
            }
            info!(
                interval_secs = config.cluster.trunk_reconcile_interval_secs,
                tls = ?config.sip.advertised_tls_address(),
                srtp = config.cluster.trunk_srtp,
                rtp_timeout_secs = config.cluster.trunk_rtp_timeout_secs,
                "Inter-node conference trunks enabled"
            );
            Some(manager)
        } else {
            warn!(
                "Inter-node conference trunks disabled: set sip.tls_bind, sip.tls_client_ca_path \
                 and a TLS certificate so rooms can span conference nodes"
            );
            None
        };

        // Cross-node control (phase 3): forward lock/kick/mute/gain/
        // announce/end to the other nodes hosting a room, and accept the
        // same from them on /internal, all under one shared secret.
        // On while `cluster.secret` is set, which is live
        // (`docs/LIVE_SETTINGS.md` L5).
        if cluster_secrets.current().is_some() {
            info!(
                http = %config.advertised_http_address(),
                "Cross-node conference control enabled"
            );
        } else {
            warn!(
                "Cross-node conference control disabled: set cluster.secret (the same on \
                 every conference node) so lock, kick, mute, gain, announce and end reach \
                 every node hosting a room"
            );
        }
        let control = Some(Arc::new(control::ClusterControl::new(
            config.service.node_id.clone(),
            registry.clone(),
            Arc::clone(cm.members_map()),
            Arc::clone(&cluster_secrets),
        )));
        cluster_control = control;

        struct RedisRoomRegistry {
            registry: fcp_cluster::ConferenceRegistry,
            trunks: Option<Arc<trunks::TrunkManager>>,
            /// Membership's active-call counter: the load this node
            /// advertises, read by every heartbeat.
            active_calls: Arc<std::sync::atomic::AtomicUsize>,
            /// Live cluster members, to find a webinar's stage.
            members: Arc<dashmap::DashMap<String, fcp_cluster::ClusterMember>>,
        }
        #[async_trait::async_trait]
        impl conference_handler::RoomRegistry for RedisRoomRegistry {
            fn node_callers_changed(&self, total: usize) {
                self.active_calls
                    .store(total, std::sync::atomic::Ordering::Relaxed);
            }

            async fn room_locked(&self, tenant_id: &str, room_number: &str) -> bool {
                match self.registry.room(tenant_id, room_number).await {
                    Ok(record) => record.locked,
                    Err(e) => {
                        warn!(error = %e, room = %room_number, "Conference registry lock lookup failed; room starts unlocked");
                        false
                    }
                }
            }

            async fn claim_stage(
                &self,
                tenant_id: &str,
                room_number: &str,
            ) -> conference_handler::StageClaim {
                use conference_handler::StageClaim;
                let record = match self.registry.room(tenant_id, room_number).await {
                    Ok(record) => record,
                    Err(e) => {
                        warn!(error = %e, room = %room_number, "Conference registry read failed; the webinar's stage is left alone");
                        return StageClaim::Unknown;
                    }
                };
                let me = self.registry.node_id().to_string();
                let alive = |id: &str| {
                    self.members.get(id).is_some_and(|m| {
                        m.node_type == fcp_cluster::CONFERENCE_NODE_TYPE && !m.draining
                    })
                };
                // A stage that stopped hosting the room, left the cluster
                // or is draining has gone, and is taken from it.
                let gone = match record.stage.as_deref() {
                    Some(stage) if stage == me => None,
                    Some(stage) if record.live_stage().is_some() && alive(stage) => {
                        return match self.members.get(stage) {
                            Some(m) => StageClaim::Elsewhere(Box::new(m.value().clone())),
                            None => StageClaim::Unknown,
                        };
                    }
                    other => other.map(str::to_string),
                };
                match self
                    .registry
                    .claim_stage(tenant_id, room_number, gone.as_deref())
                    .await
                {
                    Ok(holder) if holder == me => {
                        info!(room = %room_number, taken_from = gone.as_deref().unwrap_or("-"), "This node is the webinar's stage");
                        StageClaim::Mine
                    }
                    Ok(holder) => match self.members.get(&holder) {
                        Some(m) => StageClaim::Elsewhere(Box::new(m.value().clone())),
                        None => StageClaim::Unknown,
                    },
                    Err(e) => {
                        warn!(error = %e, room = %room_number, "The webinar's stage could not be claimed");
                        StageClaim::Unknown
                    }
                }
            }

            async fn keep_rescue_tickets(
                &self,
                tenant_id: &str,
                room_number: &str,
                tickets: Vec<(String, String)>,
                ttl: std::time::Duration,
            ) {
                if let Err(e) = self
                    .registry
                    .keep_rescue_tickets(tenant_id, room_number, &tickets, ttl.as_secs())
                    .await
                {
                    warn!(error = %e, room = %room_number, "Callers' migration tickets not kept; a node failure would ask them to join afresh");
                }
            }

            async fn release_stage(&self, tenant_id: &str, room_number: &str) {
                if let Err(e) = self.registry.release_stage(tenant_id, room_number).await {
                    warn!(error = %e, room = %room_number, "The webinar's stage could not be given up");
                }
            }

            fn room_participants_changed(
                &self,
                tenant_id: String,
                room_number: String,
                participants: usize,
            ) {
                let registry = self.registry.clone();
                let trunks = self.trunks.clone();
                tokio::spawn(async move {
                    if let Err(e) = registry
                        .set_participants(&tenant_id, &room_number, participants)
                        .await
                    {
                        warn!(error = %e, room = %room_number, "Conference registry update failed");
                    }
                    // Our own count just changed: dial or drop trunks now
                    // rather than waiting for the next reconcile tick.
                    if let Some(trunks) = trunks {
                        trunks.reconcile_room(&tenant_id, &room_number).await;
                    }
                });
            }
        }
        conference_handler.set_room_registry(Arc::new(RedisRoomRegistry {
            registry: registry.clone(),
            trunks: trunk_manager,
            active_calls: cm.active_calls_counter(),
            members: Arc::clone(cm.members_map()),
        }));

        let refresh_handler = Arc::clone(&conference_handler);
        let refresh_registry = registry.clone();
        let refresh_secs = config.cluster.heartbeat_interval_secs.clamp(5, 30);
        let refresh_calls = cm.active_calls_counter();
        let refresh_budget = Arc::clone(&video_capacity);
        let refresh_cm_budget = cm.video_budget_handle();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(refresh_secs));
            loop {
                interval.tick().await;
                // Load and video budget travel with the next heartbeat.
                refresh_calls.store(
                    refresh_handler.session_count(),
                    std::sync::atomic::Ordering::Relaxed,
                );
                refresh_handler.recompute_video_capacity();
                refresh_cm_budget.set(
                    refresh_budget
                        .budgets()
                        .iter()
                        .map(cluster_budget)
                        .collect(),
                );
                for (key, _) in refresh_handler.active_rooms() {
                    let count = refresh_handler.countable_participants(&key);
                    if let Err(e) = refresh_registry
                        .set_participants(&key.tenant.to_string(), &key.room, count)
                        .await
                    {
                        warn!(error = %e, room = %key, "Conference registry refresh failed");
                    }
                    refresh_handler.keep_rescue_tickets(&key).await;
                }
            }
        });
        info!("Conference registry publishing enabled");
    }

    if config.ai.enabled {
        info!(model = %config.ai.model, "AI participant support enabled");
    }

    info!(
        sample_rate = config.conference.sample_rate,
        frame_size = config.conference.frame_size,
        "ConferenceBridge created"
    );

    // 18. Create SipMessageHandler
    //     flow_handler = None (conference doesn't use flows)
    //     The conference handler is wired via the conference_handler field
    let handler =
        Arc::new(
            SipMessageHandler::new(
                Arc::clone(&transaction_manager_ref),
                Arc::clone(&dialog_manager_ref),
                local_uri,
                None, // No media profile — conference server handles RTP directly, no B2BUA anchoring
                local_addr,
                config.media.rtp_port_start,
                None, // registrar = None
                None, // routing_service = None
                Arc::clone(&call_manager),
                Some(Arc::clone(&uac)),
                Some(Arc::clone(&dyn_storage)),
                None, // No media manager — prevents evaluate_media_anchoring from anchoring
                None, // No media config — conference handles its own RTP
                None, // flow_handler = None
                config.b2bua.clone(),
                outbound_route_provider,
                None, // No PBX handler
                Some(Arc::clone(&conference_handler)
                    as Arc<dyn fcp_sip::conference::ConferenceHandler>),
                None,          // No queue handler
                None,          // presence_handler
                None,          // cluster_parking
                String::new(), // node_id
            )?
            .with_default_tenant_id(config.service.default_tenant_id)
            // The same peers the conference handler believes: the SIP
            // handler dispatches to it, so this is where a claim is
            // taken away (`docs/EDGE_SECURITY.md` §2.3).
            .with_trusted_edges(fcp_sip::emergency::TrustedEdges::parse(
                &config.sip.trusted_edges,
            )?),
        );

    // 19. Create and start TransportListener
    let udp_bind: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;
    let tcp_bind: std::net::SocketAddr = config
        .sip
        .tcp_bind
        .parse()
        .context("Invalid TCP bind address")?;
    let ws_bind = config
        .sip
        .ws_bind
        .as_deref()
        .map(|bind| bind.parse().context("Invalid WS bind address"))
        .transpose()?;
    let wss_bind = config
        .sip
        .wss_bind
        .as_deref()
        .map(|bind| bind.parse().context("Invalid WSS bind address"))
        .transpose()?;

    #[cfg(feature = "tls")]
    let tls_bind = config
        .sip
        .tls_bind
        .as_deref()
        .map(|bind| bind.parse().context("Invalid TLS bind address"))
        .transpose()?;
    #[cfg(feature = "tls")]
    let tls_client_auth = Some(
        config
            .sip
            .tls_client_auth
            .parse::<fcp_sip::ClientAuthMode>()
            .map_err(|e| anyhow::anyhow!("sip.tls_client_auth: {e}"))?,
    );

    let listener_config = ListenerConfig {
        udp_bind: Some(udp_bind),
        tcp_bind: Some(tcp_bind),
        #[cfg(feature = "tls")]
        tls_bind,
        #[cfg(feature = "tls")]
        tls_cert: config.sip.tls_cert_path.clone(),
        #[cfg(feature = "tls")]
        tls_key: config.sip.tls_key_path.clone(),
        #[cfg(feature = "tls")]
        tls_client_ca: config.sip.tls_client_ca_path.clone(),
        #[cfg(feature = "tls")]
        tls_client_auth,
        ws_bind,
        wss_bind,
        // `[sip] tls_cert_path` and `tls_key_path`, and the files they
        // name (L1).
        #[cfg(feature = "tls")]
        tls_source: Some({
            let sip = settings.section(|c: &ConferenceServerConfig| c.sip.clone());
            fcp_sip::listener::TlsSource::new(move || {
                let sip = sip.get();
                fcp_sip::listener::TlsFiles {
                    cert: sip.tls_cert_path.clone(),
                    key: sip.tls_key_path.clone(),
                    client_ca: sip.tls_client_ca_path.clone(),
                    client_auth: sip.tls_client_auth.parse().ok(),
                }
            })
        }),
    };

    // What one source may send, and the peers that carry many parties'
    // traffic and are exempt (`docs/DEEP_TESTING.md` D2c).
    fcp_settings::client::follow_sip_limit(
        settings.section(|c: &ConferenceServerConfig| c.sip.max_messages_per_source),
    )?;
    let exemptions: Exemptions = {
        let members = _cluster_manager.as_ref().map(|(cm, _)| cm.sip_peer_check());
        Arc::new(move |sip: &config::SipSection| {
            let mut exempt = fcp_sip::ingress::Exemptions::new()
                .networks(
                    "[sip] trusted_sources",
                    fcp_sip::emergency::TrustedEdges::parse(&sip.trusted_sources)
                        .context("[sip] trusted_sources")?,
                )
                .networks(
                    "[sip] trusted_edges",
                    fcp_sip::emergency::TrustedEdges::parse(&sip.trusted_edges)?,
                );
            if let Some(check) = &members {
                exempt = exempt.check("cluster members", Arc::clone(check));
            }
            exempt.install();
            Ok(())
        })
    };
    exemptions(&config.sip)?;

    let handler_dyn: Arc<dyn InboundMessageHandler> =
        Arc::clone(&handler) as Arc<dyn InboundMessageHandler>;
    let mut listener = TransportListener::new(listener_config, handler_dyn);
    listener
        .start()
        .await
        .context("Failed to start transport listeners")?;

    // 20. Spawn TCP response routing task
    let handler_clone = Arc::clone(&handler);
    let mut client_rx = client_rx;
    tokio::spawn(async move {
        while let Some(packet) = client_rx.recv().await {
            let txn_transport = match packet.transport() {
                SipTransportKind::Udp => SipTransactionTransportKind::Udp,
                SipTransportKind::Tcp => SipTransactionTransportKind::Tcp,
                SipTransportKind::Tls => SipTransactionTransportKind::Tls,
                SipTransportKind::Ws => SipTransactionTransportKind::Ws,
                SipTransportKind::Wss => SipTransactionTransportKind::Wss,
                SipTransportKind::Sctp => SipTransactionTransportKind::Sctp,
                SipTransportKind::TlsSctp => SipTransactionTransportKind::TlsSctp,
            };

            if let Err(e) = handler_clone
                .handle_inbound(
                    txn_transport,
                    packet.peer(),
                    packet.payload().clone(),
                    packet.stream().cloned(),
                    packet.peer_identity().cloned(),
                )
                .await
            {
                tracing::error!("Failed to handle inbound TCP response: {}", e);
            }
        }
    });

    // 20b. Tell the peers hosting a room who is speaking here, often
    // enough that every node runs the active-speaker rule over the same
    // candidates (docs/DISTRIBUTED_CONFERENCING.md). Only rooms that
    // have video and a trunk are announced; there is nobody to tell
    // otherwise.
    if let Some(control) = cluster_control.clone() {
        let handler = Arc::clone(&conference_handler);
        // The interval read at each pass (`cluster.speaker_interval_ms` is
        // live, `docs/LIVE_SETTINGS.md` L3); 0 pauses the announcer.
        let cluster_now = settings.section(|c: &ConferenceServerConfig| c.cluster.clone());
        tokio::spawn(supervise_task("speaker-announcer", async move {
            loop {
                let ms = cluster_now.get().speaker_interval_ms;
                if ms == 0 {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
                let interval = Duration::from_millis(ms);
                tokio::time::sleep(interval).await;
                // A claim that has not been refreshed in a few intervals
                // belongs to a node that has gone quiet.
                let max_age = interval * 5;
                handler.expire_speaker_claims(max_age);
                handler.expire_content_claims(max_age);
                for key in handler.rooms_with_trunked_video() {
                    // A room whose speaker is a peer's caller is that
                    // peer's to announce; `local_speaker_claim` says so
                    // by returning nothing. The same for a shared screen
                    // (§15.6, 7d): the presenter's own node claims it.
                    let tenant = key.tenant.to_string();
                    if let Some(claim) = handler.local_speaker_claim(&key) {
                        control.announce_speaker(&tenant, &key.room, claim).await;
                    }
                    if let Some(claim) = handler.local_content_claim(&key) {
                        control.announce_content(&tenant, &key.room, claim).await;
                    }
                    // Each peer this node forwards with is told whose each
                    // stream is and what is wanted of it (§2.8).
                    for (peer, ann) in handler.forwarding_announcements(&key) {
                        if let Ok(body) = serde_json::to_value(&ann) {
                            control
                                .announce_forwarding(&tenant, &key.room, &peer, body)
                                .await;
                        }
                    }
                }
            }
        }));
        info!(
            interval_ms = speaker_interval_ms,
            "Cross-node active-speaker and shared-screen announcer started"
        );
    }

    // 20c. A webinar across nodes (docs/WEBINARS.md §2.7): its stage tells
    // each edge the sitting, phase, stage and audience once a second, and
    // each edge tells the stage its audience, hands and promoted attendees.
    if let Some(control) = cluster_control.clone() {
        let handler = Arc::clone(&conference_handler);
        tokio::spawn(supervise_task("webinar-tree", async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                // A node that said nothing for a few seconds has gone.
                handler.expire_tree_news(Duration::from_secs(5));
                // A stage that ended tells its edges first: it may be gone
                // from its own room already.
                for (key, news) in handler.take_tree_endings() {
                    let path = format!("/conferences/{}/webinar/stage-news", key.room);
                    if let Ok(body) = serde_json::to_value(&news) {
                        let _ = control
                            .broadcast(
                                &key.tenant.to_string(),
                                &key.room,
                                reqwest::Method::POST,
                                &path,
                                Some(body),
                            )
                            .await;
                    }
                }
                for key in handler.tree_rooms() {
                    let tenant = key.tenant.to_string();
                    match handler.tree_news(&key) {
                        Some(conference_handler::TreeNews::Stage(news)) => {
                            let path = format!("/conferences/{}/webinar/stage-news", key.room);
                            if let Ok(body) = serde_json::to_value(&news) {
                                let _ = control
                                    .broadcast(
                                        &tenant,
                                        &key.room,
                                        reqwest::Method::POST,
                                        &path,
                                        Some(body),
                                    )
                                    .await;
                            }
                            // Each edge's own share of the questions and chat.
                            let path = format!("/conferences/{}/webinar/qa-news", key.room);
                            for (edge, qa) in handler.qa_news_for_edges(&key) {
                                if let Ok(body) = serde_json::to_value(&qa) {
                                    let _ = control
                                        .send_to_node(
                                            &edge,
                                            &tenant,
                                            reqwest::Method::POST,
                                            &path,
                                            Some(body),
                                        )
                                        .await;
                                }
                            }
                        }
                        Some(conference_handler::TreeNews::Edge { stage, news }) => {
                            let path = format!("/conferences/{}/webinar/edge-news", key.room);
                            if let Ok(body) = serde_json::to_value(&news) {
                                let _ = control
                                    .send_to_node(
                                        &stage,
                                        &tenant,
                                        reqwest::Method::POST,
                                        &path,
                                        Some(body),
                                    )
                                    .await;
                            }
                        }
                        None => {}
                    }
                }
            }
        }));
    }

    // 21. Spawn HTTP server (conference API)
    let events_dropped = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let conf_state = Arc::new(health::ConferenceState {
        replica: replica_health.clone(),
        drain: Arc::clone(&drain),
        bridge: Arc::clone(&bridge),
        storage: Arc::clone(&dyn_storage),
        conference_handler: Arc::clone(&conference_handler),
        call_manager: Arc::clone(&call_manager),
        event_bus: Arc::clone(&event_bus) as Arc<dyn fcp_events::EventPublisher>,
        default_tenant_id: config.service.default_tenant_id,
        start_time: Instant::now(),
        auth: settings
            .section(|c: &ConferenceServerConfig| (c.http.auth_enabled, c.http.auth_token.clone())),
        limits: settings.section(|c: &ConferenceServerConfig| health::HttpLimits {
            rate_limit_rps: c.http.rate_limit_rps,
            max_body_bytes: c.http.max_body_size_kb * 1024,
        }),
        event_subscriber: Arc::clone(&event_bus),
        events_dropped: Arc::clone(&events_dropped),
        // Without membership there is no control to authenticate.
        cluster_secrets: if cluster_control.is_some() {
            Arc::clone(&cluster_secrets)
        } else {
            Arc::default()
        },
        control: cluster_control,
        #[cfg(feature = "storage-redis")]
        cluster: _cluster_manager.as_ref().map(|(cm, _)| Arc::clone(cm)),
    });
    let http_bind = settings.section(|c: &ConferenceServerConfig| c.http.bind_address);
    tokio::spawn(supervise_task("http-server", async move {
        if let Err(e) = health::run_http_server(http_bind, conf_state).await {
            tracing::error!(%e, "HTTP API server exited");
        }
    }));

    // 22. Spawn recording cleanup task. It runs whether or not this node
    // sets a retention of its own: the tenants' policies are the first
    // word on how long a recording is kept, and only the file sweep
    // needs the node's own setting.
    {
        let recordings_dir = config.conference.recordings_dir.clone();
        let default_retention_days = config
            .conference
            .recording_retention_days
            .filter(|d| *d > 0);
        let sweep_now: SweepNow = {
            let handler = Arc::clone(&conference_handler);
            Arc::new(move || {
                let conf = handler.conference_config.read();
                (
                    conf.recording_retention_days.filter(|d| *d > 0),
                    conf.recording_cleanup_interval_secs,
                )
            })
        };
        let cleanup_storage = Arc::clone(&dyn_storage);
        let cleanup_node = config.service.node_id.clone();
        // The bucket as it is at each sweep: `[conference.hls] s3` is live.
        let cleanup_bucket: BucketNow = {
            let handler = Arc::clone(&conference_handler);
            Arc::new(move || handler.hls_bucket())
        };
        // Anything this node was recording when it last stopped is
        // finished off before the sweep can call it expired.
        close_off_orphaned_recordings(&dyn_storage, &config.service.node_id).await;
        tokio::spawn(supervise_task("recording-cleanup", async move {
            // What the sweep deletes is this node's doing, in the deletion
            // log (docs/COMPLIANCE_FOLLOWUPS.md §7).
            let deleter = fcp_core::compliance::Deleter::new(
                fcp_core::compliance::DeletionCause::NodeSweep,
                cleanup_node.clone(),
            );
            fcp_core::compliance::deleting_as(
                deleter,
                run_recording_cleanup(
                    recordings_dir,
                    sweep_now,
                    cleanup_storage,
                    cleanup_node,
                    cleanup_bucket,
                ),
            )
            .await;
        }));
        info!(
            retention_days = ?default_retention_days,
            "Recording cleanup task started"
        );
    }

    // 24a. Spawn session timer reaper (RFC 4028): always running, every
    // quarter of `session_expires_secs` as it is at each pass (at most
    // 30 s), so a session this server refreshes is refreshed near half its
    // interval and an expired one ended soon after; idle while that is 0
    // (live, `docs/LIVE_SETTINGS.md` L3).
    {
        let reaper_handler = Arc::clone(&conference_handler);
        tokio::spawn(supervise_task("session-reaper", async move {
            loop {
                let expires = reaper_handler.conference_config.read().session_expires_secs;
                let interval = Duration::from_secs((expires / 4).clamp(1, 30));
                tokio::time::sleep(interval).await;
                if reaper_handler.conference_config.read().session_expires_secs > 0 {
                    reaper_handler.reap_expired_sessions().await;
                }
            }
        }));
        info!(
            session_expires_secs = config.conference.session_expires_secs,
            "Session timer reaper started"
        );
    }

    // 24a2. Spawn DTMF dial-out request poller
    {
        // Chat posted or deleted, sent to those who asked for it
        // (`docs/WEBINARS.md` §2.5) a few times a second.
        let chat_handler = Arc::clone(&conference_handler);
        tokio::spawn(supervise_task("chat-flush", async move {
            let mut tick = tokio::time::interval(conference_handler::CHAT_FLUSH);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                chat_handler.flush_chat();
            }
        }));
        let dialout_handler = Arc::clone(&conference_handler);
        let dialout_bridge = Arc::clone(&bridge);
        tokio::spawn(supervise_task("dtmf-dialout-poller", async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                // Questions that changed, told to those who asked to be
                // told (`docs/WEBINARS.md` §2.5), coalesced to once a second.
                dialout_handler.flush_questions();
                // A live webinar whose stage stayed empty ends (§2.6).
                let grace = dialout_handler
                    .conference_config
                    .read()
                    .webinar_stage_grace_secs;
                dialout_handler.end_empty_stages(Duration::from_secs(grace));

                // Check each active room for pending requests
                for room_id in dialout_bridge.list_rooms() {
                    if let Ok(room) = dialout_bridge.get_room(&room_id) {
                        // Check for end-conference request (host pressed *00)
                        if room.take_end_conference_request() {
                            let handler = Arc::clone(&dialout_handler);
                            let rn = room_id.clone();
                            let ending_samples =
                                handler.feedback.at(room.format().sample_rate).ending;
                            // A webinar ends by a host's hand (§2.6).
                            handler.sitting_destroyed(&rn, "host");
                            tokio::spawn(async move {
                                info!(room = %rn, "Processing end-conference request");
                                // Play ending announcement to each participant's RTP socket
                                if let Some(ref pcm) = ending_samples {
                                    handler.play_to_all_participants(&rn, pcm).await;
                                }
                                // Now send BYE to all
                                match handler.destroy_conference(&rn).await {
                                    Ok(n) => {
                                        info!(room = %rn, kicked = n, "Conference ended by host")
                                    }
                                    Err(e) => {
                                        warn!(room = %rn, error = %e, "Failed to end conference")
                                    }
                                }
                            });
                            continue;
                        }

                        // A host's `*95`: the webinar goes live (§2.6).
                        for pid in room.drain_go_live_requests() {
                            dialout_handler.take_go_live(&room_id, &pid);
                        }

                        // A hand raised or lowered by `*4` (`docs/WEBINARS.md`
                        // §2.5), oldest first.
                        for pid in room.drain_hand_requests() {
                            if let Err(e) = dialout_handler.toggle_hand(&room_id, &pid) {
                                tracing::debug!(room = %room_id, participant = %pid, error = %e, "A raised hand not taken");
                            }
                        }

                        // Check for dial-out requests
                        let requests = room.drain_dial_out_requests();
                        for destination in requests {
                            let handler = Arc::clone(&dialout_handler);
                            let rn = room_id.clone();
                            let dest = destination.clone();
                            tokio::spawn(async move {
                                info!(room = %rn, destination = %dest, "Processing DTMF dial-out request");
                                match handler.dial_out(&rn, &dest, None, None).await {
                                    Ok(pid) => {
                                        info!(room = %rn, destination = %dest, participant = %pid, "DTMF dial-out connected")
                                    }
                                    Err(e) => {
                                        warn!(room = %rn, destination = %dest, error = %e, "DTMF dial-out failed")
                                    }
                                }
                            });
                        }
                    }
                }
            }
        }));
        info!("DTMF dial-out poller started");
    }

    // 24b. Spawn recording size monitor: always running, the cap and the
    // interval read at each pass and nothing checked while the cap is 0
    // (live, `docs/LIVE_SETTINGS.md` L3).
    {
        let monitor_handler = Arc::clone(&conference_handler);
        tokio::spawn(supervise_task("recording-size-monitor", async move {
            loop {
                let (max_mb, every) = {
                    let conf = monitor_handler.conference_config.read();
                    (
                        conf.max_recording_size_mb,
                        conf.recording_size_check_interval_secs,
                    )
                };
                tokio::time::sleep(Duration::from_secs(every.max(1))).await;
                if max_mb == 0 {
                    continue;
                }
                let max_bytes = max_mb * 1024 * 1024;
                // Every recording this node is making, checked against
                // the cap by its own path rather than by guessing the
                // room from a filename.
                for recording in monitor_handler.active_recordings() {
                    let Ok(meta) = tokio::fs::metadata(&recording.path).await else {
                        continue;
                    };
                    if meta.len() <= max_bytes {
                        continue;
                    }
                    warn!(
                        room = %recording.room_number,
                        recording = %recording.id,
                        size_mb = meta.len() / (1024 * 1024),
                        max_mb = max_bytes / (1024 * 1024),
                        "Recording size limit reached, stopping"
                    );
                    let key = RoomKey::new(recording.tenant_id, recording.room_number.clone());
                    if let Err(e) = monitor_handler.stop_room_recording(&key).await {
                        warn!(
                            room = %recording.room_number,
                            error = %e,
                            "Failed to stop recording on size limit"
                        );
                    }
                }
            }
        }));
        info!(
            max_mb = config.conference.max_recording_size_mb,
            "Recording size monitor started"
        );
    }

    // 24c. Forward the node's events to the events server, started again
    // when `[events]` changes (live).
    {
        let event_bus = Arc::clone(&event_bus);
        let node_id = config.service.node_id.clone();
        let dropped = Arc::clone(&events_dropped);
        fcp_settings::client::respawn(
            settings.section(|c: &ConferenceServerConfig| c.events.clone()),
            move |events: &config::EventsSection| {
                let url = events.server_url.clone()?;
                info!(events_url = %url, "Event forwarding enabled");
                let (event_bus, events, node_id, dropped) = (
                    Arc::clone(&event_bus),
                    events.clone(),
                    node_id.clone(),
                    Arc::clone(&dropped),
                );
                Some(tokio::spawn(supervise_task(
                    "event-forwarder",
                    async move {
                        if let Err(e) =
                            run_event_forwarder(event_bus, &url, &events, node_id, dropped).await
                        {
                            tracing::error!(%e, "Event forwarder task failed");
                        }
                    },
                )))
            },
        );
    }

    // 23. Log startup summary
    info!(
        udp = %config.sip.udp_bind,
        tcp = %config.sip.tcp_bind,
        http = %config.http.bind_address,
        rtp_ports = format!("{}-{}", config.media.rtp_port_start, config.media.rtp_port_end),
        trunks = trunk_set.platform().len(),
        events_forwarding = config.events.server_url.is_some(),
        "fcp-conference ready — listening for SIP INVITE messages"
    );

    // Live settings (docs/CONFIGURATION_IN_DATABASE.md C7): what the
    // node holds is told when the admin changes it.
    tokio::spawn(apply_live(
        settings.subscribe(),
        LiveParts {
            admission: Arc::clone(&admission),
            handler: Arc::clone(&handler),
            conference: Arc::clone(&conference_handler),
            drain: Arc::clone(&drain),
            exemptions: Arc::clone(&exemptions),
            tones: default_tones.clone(),
            video_capacity: Arc::clone(&video_capacity),
            codec_threads,
            replica: replica_health.clone(),
            cluster_secrets: Arc::clone(&cluster_secrets),
        },
    ));

    // 25. Wait for shutdown signal
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("Failed to register SIGTERM handler")?;

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            info!("Received SIGINT (Ctrl+C), initiating graceful shutdown...");
        }
        _ = sigterm.recv() => {
            info!("Received SIGTERM, initiating graceful shutdown...");
        }
    }

    // 25. Graceful shutdown: drain, then hang up, then leave the cluster.
    //
    // One sequence, the same one every routing binary runs
    // (`docs/CAPACITY_AND_SURVIVABILITY.md` §6), and the same one
    // `POST /drain` starts: tell the cluster, refuse new callers, move
    // the ones here to other nodes (phase 5), wait for whoever is left
    // until `drain_wait_secs`, and hang them up saying why. A drain this
    // node is already running is taken over rather than restarted, and a
    // second signal cuts the wait short.
    fcp_sip::drain::drain_for_shutdown(&drain).await;

    // Rooms this node hosts, for the registry once they are gone.
    #[cfg(feature = "storage-redis")]
    let hosted_rooms: Vec<(String, String)> = conference_handler
        .active_rooms()
        .into_iter()
        .map(|(key, _)| (key.tenant.to_string(), key.room))
        .collect();

    // As the settings have it now: `service.shutdown_timeout_secs` is live.
    let config = settings.current();
    let shutdown_timeout = Duration::from_secs(config.service.shutdown_timeout_secs);
    info!(
        timeout_secs = config.service.shutdown_timeout_secs,
        "Shutting down conference sessions..."
    );
    if shutdown_timeout.is_zero() {
        conference_handler.shutdown().await;
    } else {
        match tokio::time::timeout(shutdown_timeout, conference_handler.shutdown()).await {
            Ok(()) => info!("All conference sessions shut down cleanly"),
            Err(_) => warn!(
                timeout_secs = config.service.shutdown_timeout_secs,
                remaining_sessions = conference_handler.session_count(),
                "Shutdown timeout reached, force-closing remaining sessions"
            ),
        }
    }

    // Leave every room in the registry now, awaited, rather than trusting
    // the per-session updates spawned during shutdown to land before the
    // process exits; then drop out of membership.
    #[cfg(feature = "storage-redis")]
    if let Some((ref cm, ref registry)) = _cluster_manager {
        for (tenant, room) in &hosted_rooms {
            if let Err(e) = registry.leave_room(tenant, room).await {
                warn!(room = %room, error = %e, "Could not leave room in conference registry");
            }
        }
        cm.shutdown().await;
    }
    #[cfg(feature = "storage-redis")]
    if let Some(beacon) = &beacon {
        beacon.shutdown().await;
    }

    if let Some(tx) = trunk_shutdown_tx {
        let _ = tx.send(true);
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    // The legs' records, written as the rooms emptied, leave before we do.
    if let Some(writer) = call_manager.cdr_writer() {
        writer.flush(Duration::from_secs(5)).await;
    }
    listener.stop().await?;
    info!("Shutdown complete");
    Ok(())
}

/// Create a transport dispatcher with shared TCP pool.
async fn create_transport_dispatcher(
    config: &ConferenceServerConfig,
    tcp_pool: Arc<ConnectionPool>,
    #[allow(unused_variables)] sip: fcp_settings::client::Settings<
        fcp_settings::conference::SipSection,
    >,
) -> Result<Arc<fcp_sip::transport::RealTransportDispatcher>> {
    use fcp_sip::transport::RealTransportDispatcher;

    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    let socket = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )
    .context("Failed to create UDP socket")?;
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&bind_addr.into())?;
    let std_socket: std::net::UdpSocket = socket.into();
    let udp_socket = tokio::net::UdpSocket::from_std(std_socket)?;

    #[allow(unused_mut)]
    let mut dispatcher =
        RealTransportDispatcher::new_with_pool(Some(Arc::new(udp_socket)), tcp_pool);

    // Outbound TLS: system roots plus the cluster CA (peers dialed by
    // address are accepted under the name their certificate carries), and
    // this node's certificate presented to peers that ask (mutual TLS).
    // Kept current with the settings and the files they name (L1), so a
    // CA or identity set later is taken too.
    #[cfg(feature = "tls")]
    {
        let tls_client =
            RealTransportDispatcher::reloading_tls_client_config("sip client", move || {
                let sip = sip.get();
                let identity = sip.tls_client_identity();
                fcp_sip::transport::TlsClientFiles {
                    private_ca: sip.tls_client_ca_path.clone(),
                    cert: identity.map(|(c, _)| c.to_string()),
                    key: identity.map(|(_, k)| k.to_string()),
                }
            })
            .context("Failed to build outbound TLS client config")?;
        dispatcher = dispatcher.with_reloading_tls_config(&tls_client);
        info!(
            client_ca = ?config.sip.tls_client_ca_path,
            client_cert = ?config.sip.tls_client_identity().map(|(c, _)| c.to_string()),
            "Outbound SIP/TLS configured"
        );
    }

    Ok(Arc::new(dispatcher))
}

/// Create a UAC for outbound calls.
async fn create_uac(
    config: &ConferenceServerConfig,
    transaction_manager: Arc<TransactionManager>,
    dialog_manager: Arc<DialogManager>,
    dispatcher: Arc<fcp_sip::transport::RealTransportDispatcher>,
    credential_provider: Option<Arc<TrunkCredentialProvider>>,
) -> Result<Arc<SipUserAgentClient>> {
    let local_uri = create_local_uri(config)?;

    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    let local_addr = if let Some(ref local_ip) = config.sip.local_ip {
        let port = if bind_addr.port() == 0 {
            5060
        } else {
            bind_addr.port()
        };
        format!("{}:{}", local_ip, port)
    } else {
        let port = if bind_addr.port() == 0 {
            5060
        } else {
            bind_addr.port()
        };
        format!("{}:{}", bind_addr.ip(), port)
    };

    let resolver = Arc::new(SipResolver::from_system().context("Failed to create DNS resolver")?);

    let mut builder = IntegratedUAC::builder();
    builder = builder
        .local_uri(local_uri.as_str())?
        .local_addr(&local_addr)?
        .via_advertised_addr(&local_addr)?
        .transaction_manager(transaction_manager)
        // The handler's dialogs, so a call's B-leg goes when the call does.
        .dialog_manager(dialog_manager)
        .resolver(resolver)
        .dispatcher(dispatcher);

    if let Some(cred_provider) = credential_provider {
        builder = builder.credential_provider(cred_provider);
    }

    let integrated_uac = builder.build().context("Failed to build IntegratedUAC")?;

    Ok(Arc::new(SipUserAgentClient::new(Arc::new(integrated_uac))))
}

/// Create a local SIP URI from configuration.
fn create_local_uri(config: &ConferenceServerConfig) -> Result<SipUri> {
    let bind_addr: std::net::SocketAddr = config
        .sip
        .udp_bind
        .parse()
        .context("Invalid UDP bind address")?;

    if let Some(ref uri_str) = config.sip.local_uri {
        let uri = Uri::parse(uri_str).context("Failed to parse configured local_uri")?;
        return uri
            .as_sip()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Configured local_uri is not a SIP URI"));
    }

    let domain = if bind_addr.ip().is_unspecified() {
        config
            .sip
            .local_ip
            .as_ref()
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| "127.0.0.1".to_string())
    } else {
        bind_addr.ip().to_string()
    };

    let uri_str = if bind_addr.port() != 0 && bind_addr.port() != 5060 {
        format!("sip:conference@{}:{}", domain, bind_addr.port())
    } else {
        format!("sip:conference@{}", domain)
    };

    let uri = Uri::parse(&uri_str).context("Failed to parse local URI")?;
    uri.as_sip()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Not a SIP URI"))
}

/// Create a media manager from configuration.
async fn create_media_manager(
    config: &ConferenceServerConfig,
) -> Result<Arc<fcp_media::MediaManager>> {
    let media_config = MediaConfig {
        backend: BackendType::Embedded,
        rtp_port_start: config.media.rtp_port_start,
        rtp_port_end: config.media.rtp_port_end,
        public_ip: config.media.public_ip.clone(),
        ..Default::default()
    };

    let manager = fcp_media::MediaManager::new(media_config)
        .await
        .context("Failed to create media manager")?;

    info!(
        backend = manager.backend_name(),
        rtp_ports = format!(
            "{}-{}",
            config.media.rtp_port_start, config.media.rtp_port_end
        ),
        "Media manager created"
    );

    Ok(Arc::new(manager))
}

fn derive_local_ip(bind_addr: &str) -> String {
    if let Ok(addr) = bind_addr.parse::<std::net::SocketAddr>() {
        if !addr.ip().is_unspecified() {
            return addr.ip().to_string();
        }
    }
    auto_detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_string())
}

fn auto_detect_local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:53").ok()?;
    let addr = socket.local_addr().ok()?;
    if addr.ip().is_unspecified() || addr.ip().is_loopback() {
        return None;
    }
    Some(addr.ip().to_string())
}

/// Installs the sources exempt from the per-source SIP limit from
/// `[sip] trusted_sources` and `trusted_edges`, with the cluster's members.
type Exemptions = Arc<dyn Fn(&config::SipSection) -> Result<()> + Send + Sync>;

/// The join and exit tones the node generated at startup: what a
/// `[conference]` without its own sounds plays.
#[derive(Clone, Default)]
struct DefaultTones {
    join: Option<String>,
    exit: Option<String>,
}

impl DefaultTones {
    fn fill(&self, conference: &mut config::ConferenceSection) {
        if conference.join_sound.is_none() {
            conference.join_sound = self.join.clone();
        }
        if conference.exit_sound.is_none() {
            conference.exit_sound = self.exit.clone();
        }
    }
}

/// What the node holds that a live change is applied to.
struct LiveParts {
    admission: Arc<fcp_sbc_core::AdmissionController>,
    handler: Arc<SipMessageHandler>,
    conference: Arc<ConferenceCallHandler>,
    drain: Arc<fcp_sip::drain::Drain>,
    exemptions: Exemptions,
    tones: DefaultTones,
    video_capacity: Arc<video_capacity::VideoCapacity>,
    codec_threads: usize,
    replica: fcp_storage_postgres::ReplicaHealth,
    cluster_secrets: Arc<control::ClusterSecrets>,
}

fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// Take each live setting as the admin changes it: admission; the B2BUA's
/// policy (read per call); `[conference]` and `[ai]` into the conference
/// handler, read per room and per call (`reload_config`), the stream
/// bucket made again; the trusted edges, believed by both handlers and
/// exempt from the per-source limit with the trusted sources; the drain's
/// wait. The HTTP token is read per request, the event forwarder is
/// started again by its own handle and the shutdown timeout is read at
/// shutdown. Restart-only settings never reach here changed: the client
/// holds them as the node started.
async fn apply_live(
    mut settings: tokio::sync::watch::Receiver<Arc<ConferenceServerConfig>>,
    parts: LiveParts,
) {
    let mut was = settings.borrow_and_update().clone();
    while settings.changed().await.is_ok() {
        let now = settings.borrow_and_update().clone();
        if !same(&was.admission, &now.admission) {
            match parts.admission.update_config(now.admission.resolve()) {
                Ok(()) => info!("Admission limits changed"),
                Err(e) => warn!(error = %e, "[admission] not applied"),
            }
        }
        if !same(&was.b2bua, &now.b2bua) {
            parts.handler.set_b2bua_config(now.b2bua.clone());
            info!("B2BUA settings changed");
        }
        if !same(&was.conference, &now.conference) || !same(&was.ai, &now.ai) {
            let mut conference = now.conference.clone();
            parts.tones.fill(&mut conference);
            parts.conference.reload_config(conference, now.ai.clone());
        }
        if !same(&was.conference.hls, &now.conference.hls) {
            match hls_bucket(&now.conference.hls) {
                Ok(bucket) => parts.conference.set_hls_bucket(bucket),
                Err(e) => warn!(error = %e, "[conference.hls] s3 not applied"),
            }
        }
        if was.sip.trusted_edges != now.sip.trusted_edges {
            match fcp_sip::emergency::TrustedEdges::parse(&now.sip.trusted_edges) {
                Ok(edges) => {
                    parts.conference.set_trusted_edges(edges.clone());
                    parts.handler.set_trusted_edges(edges);
                }
                Err(e) => warn!(error = %e, "[sip] trusted_edges not applied"),
            }
        }
        if was.sip.trusted_sources != now.sip.trusted_sources
            || was.sip.trusted_edges != now.sip.trusted_edges
        {
            if let Err(e) = (parts.exemptions)(&now.sip) {
                warn!(error = %e, "[sip] trusted_sources not applied");
            }
        }
        // `docs/LIVE_SETTINGS.md` L3: the room's speech made again (the one
        // in use kept when the new cannot be made), the video budget, the
        // migration wait and the replica's lag threshold.
        if !same(&was.tts, &now.tts) {
            let tts = now.tts.clone();
            parts
                .conference
                .tts_slot()
                .rebuild("tts", async move { build_tts(&tts).await })
                .await;
        }
        if was.conference.video_egress_mbps != now.conference.video_egress_mbps {
            parts
                .video_capacity
                .set_egress_mbps(now.conference.video_egress_mbps);
        }
        if was.conference.video_budget_headroom != now.conference.video_budget_headroom {
            parts
                .video_capacity
                .set_headroom(parts.codec_threads, now.conference.video_budget_headroom);
        }
        parts
            .conference
            .set_migration_timeout(Duration::from_secs(now.cluster.migration_timeout_secs));
        // The cluster's secret, and the ones being rotated out (L5).
        if was.cluster.secret != now.cluster.secret
            || was.cluster.previous_secrets != now.cluster.previous_secrets
        {
            parts.cluster_secrets.set(
                now.cluster.secret.clone(),
                now.cluster.previous_secrets.clone(),
            );
            info!(
                enabled = now.cluster.secret.as_deref().is_some_and(|s| !s.is_empty()),
                previous = now.cluster.previous_secrets.len(),
                "[cluster] secret changed: cross-node control and migration follow it"
            );
        }
        parts
            .replica
            .set_max_lag(Duration::from_secs(now.storage.max_replica_lag_secs));
        parts.drain.set_wait_secs(now.service.drain_wait_secs);
        was = now;
    }
}

/// The command line's and environment's overrides (`FCP_CONFERENCE_*`):
/// pins, which win over the store (`docs/CONFIGURATION_IN_DATABASE.md`
/// §2.3).
fn pins(cli: &Cli) -> Result<fcp_settings::delivery::Pins> {
    let mut pins = fcp_settings::delivery::Pins::new();
    // Clap reads an empty variable as a value; an empty one pins nothing.
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    pins.set("logging.level", given(&cli.log_level))
        .set("logging.format", given(&cli.log_format))
        .set("sip.udp_bind", given(&cli.sip_bind))
        .set("sip.tcp_bind", given(&cli.sip_bind))
        .set("sip.local_ip", given(&cli.public_ip))
        .set("media.public_ip", given(&cli.public_ip))
        .set("storage.database_url", given(&cli.database_url))
        .set("http.auth_token", given(&cli.auth_token))
        .set("events.auth_token", given(&cli.events_auth_token))
        .set("conference.join_secret", given(&cli.join_secret))
        .set("cluster.secret", given(&cli.cluster_secret))
        .set("settings.admin_url", given(&cli.settings_admin_url))
        .set("settings.token", given(&cli.settings_token));
    if let Some(bind) = given(&cli.http_bind) {
        let addr: std::net::SocketAddr = bind
            .parse()
            .map_err(|e| anyhow::anyhow!("Invalid HTTP bind address '{}': {}", bind, e))?;
        pins.set("http.bind_address", Some(addr));
    }
    Ok(pins)
}

/// The bucket `[conference.hls] s3` names, when it names one: made at
/// startup and again when the section changes (live).
fn hls_bucket(hls: &config::HlsSection) -> Result<Option<Arc<recording::hls_bucket::HlsBucket>>> {
    let Some(s3) = &hls.s3 else {
        return Ok(None);
    };
    let bucket = Arc::new(recording::hls_bucket::HlsBucket::new(
        s3,
        hls.public_url.clone(),
    )?);
    info!(bucket = %bucket.location(), public_url = ?hls.public_url, "Streams are copied to a bucket");
    Ok(Some(bucket))
}

/// The room's speech from `[tts]`: none while it is off, an error when the
/// provider named cannot be made (the one in use is then kept).
async fn build_tts(
    tts: &config::TtsSection,
) -> std::result::Result<Option<Arc<fcp_media::TtsService>>, String> {
    if !tts.enabled {
        return Ok(None);
    }
    let provider = match tts.provider.as_str() {
        "local" | "kokoro" => fcp_media::TtsProviderConfig::Local {
            engine: tts.engine.clone(),
            executable_path: tts.python_path.as_ref().map(std::path::PathBuf::from),
            device: None,
        },
        "openai" => fcp_media::TtsProviderConfig::OpenAi {
            api_key: tts.api_key.clone().ok_or("OpenAI TTS requires api_key")?,
            model: "tts-1".to_string(),
        },
        "google_cloud" => fcp_media::TtsProviderConfig::GoogleCloud {
            api_key: tts
                .api_key
                .clone()
                .ok_or("Google Cloud TTS requires api_key")?,
        },
        other => return Err(format!("unknown TTS provider {other}")),
    };
    let tts_config = fcp_media::TtsConfig {
        provider,
        cache_dir: std::path::PathBuf::from(&tts.cache_dir),
        cache_max_size_mb: tts.cache_max_size_mb,
        default_language: tts.language.clone(),
        default_voice: tts.voice.clone(),
    };
    fcp_media::TtsService::new(tts_config)
        .await
        .map(|t| Some(Arc::new(t)))
        .map_err(|e| e.to_string())
}

/// The recording sweep's settings as they are now: the node's retention in
/// days, when it sets one, and the seconds between passes.
type SweepNow = Arc<dyn Fn() -> (Option<u32>, u64) + Send + Sync>;

/// The bucket streams are copied to, as it is now.
type BucketNow = Arc<dyn Fn() -> Option<Arc<recording::hls_bucket::HlsBucket>> + Send + Sync>;

fn init_tracing(logging: &config::LoggingSection) {
    // One setup for every binary, its lines shipped to Redis once the
    // service beacon starts (`docs/LOG_VIEWER.md`).
    if let Err(e) = fcp_cluster::logging::init(&logging.level, &logging.format, false) {
        eprintln!("logging: {e:#}");
    }
}

/// Periodically delete recordings that have outlived their retention.
///
/// Two sweeps, in that order. The **registry sweep** walks the tenants
/// this node holds recordings for and deletes, file and row together,
/// what is older than that tenant's `recording_retention_days` — falling
/// back to `conference.recording_retention_days` when the tenant has set
/// no policy of its own. The **file sweep** then prunes what is left by
/// age: recordings made before the registry existed, or by a node with
/// no storage behind it. It asks the registry before each delete, so a
/// file that belongs to a row is left to the row's own retention.
///
/// Uses exponential backoff on directory read failure (1min → 2min → 4min → ... → 1hr cap).
async fn run_recording_cleanup(
    recordings_dir: String,
    sweep: SweepNow,
    storage: Arc<fcp_core::storage::DynStorage>,
    node_id: String,
    hls_bucket: BucketNow,
) {
    let mut backoff = Duration::from_secs(60);
    let max_backoff = Duration::from_secs(3600);

    loop {
        // The retention and interval as they are at this pass: both are
        // live (`docs/LIVE_SETTINGS.md` L3).
        let (default_retention_days, cleanup_interval_secs) = sweep();
        let normal_interval = Duration::from_secs(cleanup_interval_secs.max(1));
        let bucket = hls_bucket();
        let registry_deleted = sweep_registered_recordings(
            &storage,
            &node_id,
            default_retention_days,
            bucket.as_deref(),
        )
        .await;
        if registry_deleted > 0 {
            info!(
                deleted = registry_deleted,
                "Recording retention: registered recordings removed"
            );
        }
        let Some(retention_days) = default_retention_days else {
            tokio::time::sleep(normal_interval).await;
            continue;
        };
        let retention = Duration::from_secs(retention_days as u64 * 86400);
        let dir = match std::fs::read_dir(&recordings_dir) {
            Ok(d) => d,
            Err(e) => {
                warn!(error = %e, backoff_secs = backoff.as_secs(), "Recording cleanup: cannot read directory, backing off");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(max_backoff);
                continue;
            }
        };

        // Success — reset backoff
        backoff = Duration::from_secs(60);

        let mut deleted = 0u32;
        for entry in dir.flatten() {
            let path = entry.path();
            // The containers a room is recorded to (§11, §15.9).
            if !matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("wav") | Some("webm") | Some("mp4")
            ) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                // Skip non-regular files (symlinks, directories) to avoid following
                // symlinks that point outside the recordings directory
                if !meta.is_file() {
                    continue;
                }
                let age = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .unwrap_or_default();
                if age > retention {
                    // A file the registry knows is the registry sweep's
                    // to remove, under its tenant's policy.
                    if let Some(store) = storage.recording_store() {
                        match store.recording_at(&node_id, &path.to_string_lossy()).await {
                            Ok(Some(_)) => continue,
                            Ok(None) => {}
                            Err(e) => {
                                warn!(path = %path.display(), error = %e, "Recording retention: could not check the registry; leaving the file alone");
                                continue;
                            }
                        }
                    }
                    if let Err(e) = std::fs::remove_file(&path) {
                        warn!(path = %path.display(), error = %e, "Failed to delete old recording");
                    } else {
                        deleted += 1;
                    }
                }
            }
        }

        if deleted > 0 {
            info!(
                deleted = deleted,
                retention_days = retention_days,
                "Recording cleanup completed"
            );
        }

        tokio::time::sleep(normal_interval).await;
    }
}

/// Delete this node's registered recordings that have outlived their
/// tenant's retention, file and row together. Returns how many went.
async fn sweep_registered_recordings(
    storage: &Arc<fcp_core::storage::DynStorage>,
    node_id: &str,
    default_retention_days: Option<u32>,
    hls_bucket: Option<&recording::hls_bucket::HlsBucket>,
) -> u32 {
    let Some(store) = storage.recording_store() else {
        return 0;
    };
    let tenants = match store.node_tenants(node_id).await {
        Ok(t) => t,
        Err(e) => {
            warn!(error = %e, "Recording retention: could not list this node's tenants");
            return 0;
        }
    };
    let now = SystemTime::now();
    let mut deleted = 0u32;
    for tenant in tenants {
        // The tenant's own policy first; the node's setting is only the
        // fallback for a tenant that has set none.
        let days = match storage.compliance_store() {
            Some(compliance) => match compliance.get_compliance_policy(&tenant).await {
                Ok(policy) => policy
                    .and_then(|p| p.recording_retention_days)
                    .or(default_retention_days),
                Err(e) => {
                    warn!(tenant = %tenant, error = %e, "Recording retention: could not read the policy");
                    default_retention_days
                }
            },
            None => default_retention_days,
        };
        let Some(days) = days.filter(|d| *d > 0) else {
            continue;
        };
        let before = now - Duration::from_secs(days as u64 * 86_400);
        let expired = match store.expired_recordings(&tenant, before).await {
            Ok(r) => r,
            Err(e) => {
                warn!(tenant = %tenant, error = %e, "Recording retention: could not list expired recordings");
                continue;
            }
        };
        for recording in expired.iter().filter(|r| r.node_id == node_id) {
            // A stream's bucket copy goes first, while its directory still
            // names the files.
            if let (Some(bucket), fcp_core::RecordingKind::Stream) = (hls_bucket, recording.kind) {
                let dir = std::path::PathBuf::from(&recording.path);
                let files = recording::hls_bucket::copied_files(&dir);
                if let Err(e) = bucket.remove(recording.file_name(), &files).await {
                    warn!(recording = %recording.id, error = %e, "Recording retention: could not remove the stream's bucket copy; keeping the row");
                    continue;
                }
            }
            // A stream's path is its directory.
            match fcp_core::recording::remove_recording_path(std::path::Path::new(&recording.path))
            {
                Ok(()) => {}
                Err(e) => {
                    warn!(recording = %recording.id, path = %recording.path, error = %e, "Recording retention: could not delete the file; keeping the row");
                    continue;
                }
            }
            match store.delete_recording(&recording.id).await {
                Ok(_) => deleted += 1,
                Err(e) => {
                    warn!(recording = %recording.id, error = %e, "Recording retention: file deleted but the row stayed")
                }
            }
        }
    }
    deleted
}

/// Close off recordings this node was making when it stopped. The file
/// is whatever was flushed before the process went; the row says so
/// rather than claiming the recording is still running.
async fn close_off_orphaned_recordings(
    storage: &Arc<fcp_core::storage::DynStorage>,
    node_id: &str,
) {
    let Some(store) = storage.recording_store() else {
        return;
    };
    let running = match store.running_recordings(node_id).await {
        Ok(r) => r,
        Err(e) => {
            warn!(error = %e, "Could not check for recordings left running by a previous run");
            return;
        }
    };
    for recording in running {
        // A stream's playlist ends, so a player replays what was written
        // rather than waiting for a live edge that will never come
        // (`docs/DEEP_TESTING_2.md` D5).
        if recording.kind == fcp_core::RecordingKind::Stream {
            end_playlist(std::path::Path::new(&recording.path));
        }
        // The file's last write (a stream's, its directory's last) is when
        // the recording really ended.
        let on_disk = fcp_core::recording::recording_on_disk(std::path::Path::new(&recording.path));
        let size = on_disk.map(|(size, _)| size).unwrap_or(0);
        let ended_at = on_disk.map(|(_, at)| at).unwrap_or_else(SystemTime::now);
        let duration = ended_at
            .duration_since(recording.started_at)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        match store
            .finish_recording(&recording.id, ended_at, duration, size)
            .await
        {
            Ok(()) => info!(
                recording = %recording.id,
                room = %recording.room_number,
                seconds = duration,
                bytes = size,
                "Closed off a recording left running by a previous run"
            ),
            Err(e) => {
                warn!(recording = %recording.id, error = %e, "Could not close off an orphaned recording")
            }
        }
    }
}

/// `EXT-X-ENDLIST` on the playlist in `dir`, unless it has it, written as
/// the writer writes it: to a temporary name, then renamed into place.
fn end_playlist(dir: &std::path::Path) {
    let playlist = dir.join(recording::hls::PLAYLIST);
    let Ok(text) = std::fs::read_to_string(&playlist) else {
        return;
    };
    if text.trim_end().ends_with("#EXT-X-ENDLIST") {
        return;
    }
    let mut ended = text;
    if !ended.ends_with('\n') {
        ended.push('\n');
    }
    ended.push_str("#EXT-X-ENDLIST\n");
    let temporary = dir.join(format!(".{}.ending", recording::hls::PLAYLIST));
    match std::fs::write(&temporary, ended).and_then(|_| std::fs::rename(&temporary, &playlist)) {
        Ok(()) => info!(dir = %dir.display(), "Ended the playlist of a stream cut short"),
        Err(e) => {
            warn!(dir = %dir.display(), error = %e, "Could not end the playlist of a stream cut short")
        }
    }
}

async fn run_event_forwarder(
    event_bus: Arc<InMemoryEventBus>,
    events_url: &str,
    events_config: &config::EventsSection,
    node_id: String,
    dropped_metric: Arc<std::sync::atomic::AtomicU64>,
) -> Result<()> {
    use std::sync::atomic::{AtomicBool, AtomicU64};

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(events_config.timeout_secs))
        .build()
        .context("Failed to create HTTP client for event forwarding")?;

    let mut stream = event_bus
        .subscribe(EventFilter::new())
        .await
        .context("Failed to subscribe to event bus")?;

    info!(url = %events_url, "Event forwarder started");

    // Circuit breaker state (shared with spawned delivery tasks)
    let consecutive_failures = Arc::new(AtomicU64::new(0));
    let circuit_open = Arc::new(AtomicBool::new(false));
    let circuit_opened_at = Arc::new(tokio::sync::Mutex::new(Instant::now()));
    let failure_threshold = events_config.circuit_breaker_threshold;
    let cooldown = Duration::from_secs(events_config.circuit_breaker_cooldown_secs);

    // Concurrency limiter
    let semaphore = Arc::new(tokio::sync::Semaphore::new(events_config.max_concurrent));
    let max_retries = events_config.max_retries;
    let auth_header = events_config
        .auth_token
        .as_deref()
        .map(|token| format!("Bearer {}", token));

    let mut delivered_events: u64 = 0;

    loop {
        match stream.next().await {
            Some(event) => {
                // Circuit breaker check
                if circuit_open.load(std::sync::atomic::Ordering::Relaxed) {
                    let opened = *circuit_opened_at.lock().await;
                    if opened.elapsed() < cooldown {
                        // Circuit open — increment shared dropped metric (visible via /metrics)
                        let total_dropped =
                            dropped_metric.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        if total_dropped % 100 == 1 {
                            warn!(
                                dropped = total_dropped,
                                cooldown_remaining_secs = (cooldown - opened.elapsed()).as_secs(),
                                "Circuit breaker OPEN — dropping events"
                            );
                        }
                        continue;
                    }
                    // Cooldown expired — transition to half-open (allow one probe)
                    info!("Circuit breaker half-open, probing...");
                    circuit_open.store(false, std::sync::atomic::Ordering::Relaxed);
                    consecutive_failures.store(0, std::sync::atomic::Ordering::Relaxed);
                }

                tracing::debug!(?event, "Forwarding event to events server");
                let client = client.clone();
                let url = events_url.to_string();
                let failures = Arc::clone(&consecutive_failures);
                let cb_open = Arc::clone(&circuit_open);
                let cb_opened_at = Arc::clone(&circuit_opened_at);
                let permit = Arc::clone(&semaphore);
                let drop_counter = Arc::clone(&dropped_metric);
                let auth_header = auth_header.clone();
                let node_id = node_id.clone();
                tokio::spawn(async move {
                    // Acquire semaphore permit to bound concurrency
                    let _permit = match permit.acquire().await {
                        Ok(p) => p,
                        Err(_) => return, // Semaphore closed (shutdown)
                    };
                    if forward_event_with_retry(
                        &client,
                        &url,
                        &event,
                        auth_header.as_deref(),
                        &node_id,
                        max_retries,
                    )
                    .await
                    {
                        // Success — reset failure counter
                        failures.store(0, std::sync::atomic::Ordering::Relaxed);
                    } else {
                        // Failure — increment dropped metric and maybe trip circuit
                        drop_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let prev = failures.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if prev + 1 >= failure_threshold
                            && !cb_open.load(std::sync::atomic::Ordering::Relaxed)
                        {
                            cb_open.store(true, std::sync::atomic::Ordering::Relaxed);
                            *cb_opened_at.lock().await = Instant::now();
                            tracing::error!(
                                consecutive_failures = prev + 1,
                                cooldown_secs = cooldown.as_secs(),
                                "Circuit breaker OPENED — event forwarding paused"
                            );
                        }
                    }
                });
                delivered_events += 1;
            }
            None => {
                warn!(
                    delivered = delivered_events,
                    dropped = dropped_metric.load(std::sync::atomic::Ordering::Relaxed),
                    "Event stream ended unexpectedly, resubscribing..."
                );
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                match event_bus.subscribe(EventFilter::new()).await {
                    Ok(new_stream) => {
                        stream = new_stream;
                        info!("Resubscribed to event bus");
                    }
                    Err(e) => {
                        warn!(%e, "Failed to resubscribe to event bus");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        }
    }
}

/// Forward a single event with exponential backoff retry.
/// Returns `true` on success, `false` if all retries exhausted.
async fn forward_event_with_retry(
    client: &reqwest::Client,
    url: &str,
    event: &fcp_events::PlatformEvent,
    auth_header: Option<&str>,
    node_id: &str,
    max_retries: u32,
) -> bool {
    let mut delay = Duration::from_millis(200);

    let json_body = match serde_json::to_vec(event) {
        Ok(body) => body,
        Err(e) => {
            warn!(error = %e, "Failed to serialize event for forwarding");
            return false;
        }
    };

    for attempt in 1..=max_retries {
        let mut request = client
            .post(url)
            .header("content-type", "application/json")
            // Which node raised it: the events server files it under this.
            .header("X-Node-ID", node_id)
            .body(json_body.clone());
        if let Some(auth_header) = auth_header {
            request = request.header("Authorization", auth_header);
        }

        match request.send().await {
            Ok(resp) => {
                if resp.status().is_success() {
                    return true;
                }
                tracing::warn!(
                    status = %resp.status(),
                    attempt = attempt,
                    "Event forward received non-2xx response"
                );
            }
            Err(e) => {
                tracing::warn!(
                    %e,
                    attempt = attempt,
                    max = max_retries,
                    "Failed to forward event"
                );
            }
        }

        if attempt < max_retries {
            tokio::time::sleep(delay).await;
            delay *= 2; // Exponential backoff
        }
    }

    tracing::error!("Event dropped after {} failed attempts", max_retries);
    false
}

/// Supervisor wrapper for long-running background tasks.
///
/// If the inner future panics, catches the panic, logs it, and does NOT restart
/// (the task is considered dead). This prevents silent task disappearance.
async fn supervise_task(
    name: &'static str,
    task: impl std::future::Future<Output = ()> + Send + 'static,
) {
    match tokio::task::spawn(task).await {
        Ok(()) => {
            warn!(task = name, "Background task exited normally");
        }
        Err(e) => {
            if e.is_panic() {
                tracing::error!(task = name, "Background task PANICKED: {}", e);
            } else {
                tracing::error!(task = name, "Background task cancelled: {}", e);
            }
        }
    }
}
