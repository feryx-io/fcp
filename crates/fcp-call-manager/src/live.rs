//! The call manager's settings applied while it runs
//! (`docs/CONFIGURATION_IN_DATABASE.md` C5).
//!
//! The settings client hands over each change whole; restart keys in it are
//! still as the process started (the client holds them back and reports
//! them pending). What is read per call reads its `Settings<S>` handle where
//! it is used; what a component holds is told here, part by part, when its
//! part changed.

use std::sync::Arc;

use serde::Serialize;
use tokio::sync::watch;
use tracing::{info, warn};

use crate::conference_placement::ClusterConferenceSelector;
use crate::config::CallManagerConfig;

/// A task started again when its part of the settings changes.
pub use fcp_settings::client::respawn;

/// What the node holds that a change is applied to.
pub struct Parts {
    pub admission: Arc<fcp_sbc_core::AdmissionController>,
    pub registrar: Option<Arc<fcp_sip::registrar::FcpRegistrar>>,
    pub handler: Arc<fcp_sip::handler::SipMessageHandler>,
    pub presence: Option<fcp_presence::PresenceManager>,
    pub presence_sip: Option<Arc<fcp_sip::presence::SipPresenceHandler>>,
    pub pbx: Option<Arc<fcp_pbx::PbxHandler>>,
    pub placement: Option<Arc<ClusterConferenceSelector>>,
    pub edge_guard: Arc<fcp_sip::edge::EdgeGuard>,
    pub drain: Arc<fcp_sip::drain::Drain>,
    pub storage: Arc<fcp_core::DynStorage>,
    /// The trunks and the platform's stored header rules (C9d), which the
    /// header rules' engine is made with.
    pub trunk_set: Arc<fcp_sbc_core::TrunkSet>,
    /// The platform's stored push apps (C9e), laid over `[push]`.
    pub push_apps: Arc<fcp_core::push::PushApps>,
    /// The per-source limit's exemptions installed again from the
    /// settings (`[sip] trusted_sources`, `[e911] trusted_edges`).
    pub exemptions: Box<dyn Fn(&CallManagerConfig) + Send + Sync>,
    /// Whose TTS service and speech recognizer are made again
    /// (`docs/LIVE_SETTINGS.md` L2).
    pub media: Arc<fcp_media::MediaManager>,
    /// The hold-music player, switched by `[media] hold_music`.
    pub hold_music: Arc<fcp_sip::hold_music::HoldMusic>,
    /// `[trunk_routing] refresh_secs`, read by every stored-records refresh.
    pub refresh_backstop: fcp_core::live::Slot<std::time::Duration>,
    /// The read replica, told `[storage] max_replica_lag_secs`.
    pub replica: fcp_storage_postgres::ReplicaHealth,
}

fn same<T: Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// `[push]`'s live keys (its apps are content: the stored ones, with the
/// file's the import has not moved).
fn push_keys(c: &CallManagerConfig) -> Option<(Option<u32>, String)> {
    c.push
        .as_ref()
        .map(|p| (p.max_expires, format!("{:?}", p.payload)))
}

/// Apply each change to what holds it, until the client is gone.
pub fn spawn(mut settings: watch::Receiver<Arc<CallManagerConfig>>, parts: Parts) {
    // The stored header rules (C9d), read with the trunks: the engine made
    // again with the settings as they are when they change.
    {
        let mut changes = parts.trunk_set.subscribe();
        let trunk_set = Arc::clone(&parts.trunk_set);
        let handler = Arc::clone(&parts.handler);
        let settings = settings.clone();
        tokio::spawn(async move {
            let mut was = trunk_set.header_rules();
            while changes.changed().await.is_ok() {
                changes.borrow_and_update();
                let now = trunk_set.header_rules();
                if now != was {
                    let config = settings.borrow().clone();
                    handler.set_header_rules(crate::build_header_rules(&config, &now));
                    was = now;
                }
            }
        });
    }
    // The stored push apps (C9e): the sender and the registrar made again
    // with `[push]` as it is when they change.
    {
        let mut changes = parts.push_apps.subscribe();
        // Apps read before this subscribed are not a change it would see:
        // apply what is held once, then follow.
        changes.mark_changed();
        let push_apps = Arc::clone(&parts.push_apps);
        let handler = Arc::clone(&parts.handler);
        let registrar = parts.registrar.clone();
        let storage = Arc::clone(&parts.storage);
        let settings = settings.clone();
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                changes.borrow_and_update();
                let config = settings.borrow().clone();
                apply_push(
                    &push_apps,
                    &config,
                    &handler,
                    registrar.as_deref(),
                    &storage,
                )
                .await;
            }
        });
    }
    tokio::spawn(async move {
        let mut was = settings.borrow_and_update().clone();
        while settings.changed().await.is_ok() {
            let now = settings.borrow_and_update().clone();
            apply(&parts, &was, &now).await;
            was = now;
        }
    });
}

async fn apply(parts: &Parts, was: &CallManagerConfig, now: &CallManagerConfig) {
    // [admission] and the legacy [calls] max_concurrent_calls.
    let admission = now.admission();
    if !same(&was.admission(), &admission) {
        match parts.admission.update_config(admission) {
            Ok(()) => info!("Admission limits changed"),
            Err(e) => warn!(error = %e, "[admission] not applied"),
        }
    }

    // [b2bua]: read per call from the handler; the conference placement
    // holds its two limits.
    if !same(&was.b2bua, &now.b2bua) {
        parts.handler.set_b2bua_config(now.b2bua.clone());
        if let Some(placement) = &parts.placement {
            placement.set_limits(
                now.b2bua.conference_node_capacity,
                now.b2bua.conference_webinar_stage_share,
            );
        }
        info!("B2BUA settings changed");
    }

    // [registrar] and authentication.
    if let Some(registrar) = &parts.registrar {
        let r = &now.registrar;
        if was.registrar.enabled != r.enabled {
            registrar.set_enabled(r.enabled);
            info!(
                enabled = r.enabled,
                "Registrar switched, for new requests (off: a session manager)"
            );
        }
        if was.registrar.auth_enabled != r.auth_enabled {
            if r.auth_enabled {
                registrar.enable_auth();
            } else {
                registrar.disable_auth();
            }
            info!(auth = r.auth_enabled, "REGISTER authentication switched");
        }
        registrar.set_auth_invites(r.auth_invites);
        registrar.set_digest_uri_check(r.digest_uri_check);
        registrar.set_expiry_limits(r.default_expires, r.min_expires, r.max_expires);
        registrar.set_realm(r.realm.clone());
        if was.registrar.domain_aliases != r.domain_aliases {
            registrar.set_domain_aliases(r.domain_aliases.clone());
        }
        if was.registrar.provisioning_url != r.provisioning_url {
            registrar.set_provisioning_url(r.provisioning_url.clone());
        }
    }
    // The presence handler checks digests as the registrar does.
    if let Some(presence_sip) = &parts.presence_sip {
        let auth = |c: &CallManagerConfig| {
            (
                c.registrar.auth_enabled,
                c.registrar.realm.clone(),
                c.registrar.digest_uri_check,
            )
        };
        if auth(was) != auth(now) {
            presence_sip.set_digest_auth(
                now.registrar
                    .auth_enabled
                    .then(|| Arc::clone(&parts.storage) as Arc<dyn fcp_core::CredentialStore>),
                now.registrar.realm.clone(),
                now.registrar.digest_uri_check,
            );
        }
    }

    // [push]: the sender and the registrar made again (its payload).
    if push_keys(was) != push_keys(now) {
        apply_push(
            &parts.push_apps,
            now,
            &parts.handler,
            parts.registrar.as_deref(),
            &parts.storage,
        )
        .await;
    }

    // [pbx]: feature codes and the node's parking range and timeout.
    if let Some(pbx) = &parts.pbx {
        if was.pbx.enabled != now.pbx.enabled {
            pbx.set_enabled(now.pbx.enabled);
            info!(
                enabled = now.pbx.enabled,
                "PBX features switched, for new calls"
            );
        }
        if !same(&was.pbx.feature_codes, &now.pbx.feature_codes) {
            pbx.set_feature_codes(now.pbx.feature_codes.clone());
            info!("Feature codes changed");
        }
        if !same(&was.pbx.parking, &now.pbx.parking) {
            pbx.parking_manager().set_config(now.pbx.parking.clone());
        }
    }

    // [presence]: the manager's limits and timers, the handler's expiry and
    // rates.
    if !same(&was.presence, &now.presence) {
        if let Some(presence) = &parts.presence {
            presence.update_config(now.presence.clone());
        }
        if let Some(presence_sip) = &parts.presence_sip {
            presence_sip.reconfigure(now.presence.default_subscription_expiry_secs);
        }
        info!("Presence settings changed");
    }

    // [e911] and [security]: the edge guard, the trusted edges, vouching.
    if was.e911.trusted_edges != now.e911.trusted_edges || !same(&was.security, &now.security) {
        match fcp_sip::emergency::TrustedEdges::parse(&now.e911.trusted_edges) {
            Ok(edges) => {
                parts.edge_guard.set(now.security.clone(), edges.clone());
                parts.handler.set_trusted_edges(edges);
            }
            Err(e) => warn!(error = %e, "[e911] trusted_edges not applied"),
        }
    }
    if was.e911.vouch_client_address != now.e911.vouch_client_address {
        parts
            .handler
            .set_client_address_vouching(now.e911.vouch_client_address);
    }

    // How long inbound TLS and TCP connections last (#627).
    if (was.registrar.max_expires, was.sip.stream_keepalive_secs)
        != (now.registrar.max_expires, now.sip.stream_keepalive_secs)
    {
        fcp_sip::flow::set_connection_lifetime(
            now.registrar.max_expires,
            now.sip.stream_keepalive_secs,
        );
        info!(
            max_expires = now.registrar.max_expires,
            keepalive_secs = now.sip.stream_keepalive_secs,
            "Inbound connection lifetime changed"
        );
    }

    // The per-source limit's exemptions.
    if was.sip.trusted_sources != now.sip.trusted_sources
        || was.e911.trusted_edges != now.e911.trusted_edges
    {
        (parts.exemptions)(now);
    }
    // Sources that keep failing authentication.
    if (
        was.sip.max_auth_failures_per_source,
        was.sip.auth_block_secs,
    ) != (
        now.sip.max_auth_failures_per_source,
        now.sip.auth_block_secs,
    ) {
        if let Some(control) = fcp_sip::auth_block::control() {
            control.configure(&fcp_core::sign_in_security::SipBlockSettings::from_toml(
                now.sip.max_auth_failures_per_source,
                now.sip.auth_block_secs,
            ));
        }
    }

    // [header_manipulation] and [stir_shaken]: made again.
    if !same(&was.header_manipulation, &now.header_manipulation) {
        parts.handler.set_header_rules(crate::build_header_rules(
            now,
            &parts.trunk_set.header_rules(),
        ));
    }
    if !same(&was.stir_shaken, &now.stir_shaken) {
        parts.handler.set_call_signer(crate::build_call_signer(now));
    }

    parts.drain.set_wait_secs(now.service.drain_wait_secs);

    apply_components(parts, was, now).await;
}

/// The keys `[media]`'s TTS service is made from.
fn tts_keys(c: &CallManagerConfig) -> impl PartialEq {
    (
        c.media.tts_engine.clone(),
        c.media.tts_python.clone(),
        c.media.tts_remote_url.clone(),
        c.media.tts_remote_token.clone(),
        c.media.tts_voice.clone(),
    )
}

/// What is built from a section, built again (`docs/LIVE_SETTINGS.md` L2):
/// what starts after the change takes the new one, what is running keeps
/// the one it took, and a build that fails keeps the one before and says
/// so on the beacon.
async fn apply_components(parts: &Parts, was: &CallManagerConfig, now: &CallManagerConfig) {
    if tts_keys(was) != tts_keys(now) {
        let made = parts
            .media
            .tts_slot()
            .rebuild("tts", crate::build_tts(now))
            .await;
        if made {
            // A local engine loads its model at the first synthesis: done
            // now rather than on a caller's time.
            if let Some(tts) = parts.media.tts_service() {
                tokio::spawn(async move {
                    if let Err(e) = tts.synthesize("warmup", Some("en-US"), None).await {
                        warn!(error = %e, "TTS warm-up failed (non-fatal)");
                    }
                });
            }
        }
    }
    if !same(&was.stt, &now.stt) {
        parts
            .media
            .stt_slot()
            .rebuild("stt", crate::build_stt(now))
            .await;
    }

    if (was.media.enable_recording, was.media.hold_music)
        != (now.media.enable_recording, now.media.hold_music)
    {
        parts
            .handler
            .set_media_switches(now.media.enable_recording, now.media.hold_music);
        parts.hold_music.set_enabled(now.media.hold_music);
        info!(
            recording = now.media.enable_recording,
            hold_music = now.media.hold_music,
            "Media switches changed, for calls from now"
        );
    }
    if was.media.codecs != now.media.codecs {
        parts.media.set_allowed_codecs(now.media.codecs.clone());
        info!(codecs = ?now.media.codecs, "The node's codecs changed, for calls from now");
    }
    if was.calls.max_call_duration_secs != now.calls.max_call_duration_secs {
        parts
            .handler
            .set_max_call_duration(std::time::Duration::from_secs(
                now.calls.max_call_duration_secs,
            ));
        info!(
            limit_secs = now.calls.max_call_duration_secs,
            "The longest a call may last changed, for calls from now"
        );
    }
    if was.calls.enable_sdp != now.calls.enable_sdp {
        parts.handler.set_media_profile(crate::media_profile(now));
    }

    if !same(&was.routing, &now.routing) {
        parts
            .handler
            .routing_slot()
            .rebuild("routing", crate::build_routing(now, &parts.storage))
            .await;
    }

    if was.trunk_routing.refresh_secs != now.trunk_routing.refresh_secs {
        parts.refresh_backstop.set(std::time::Duration::from_secs(
            now.trunk_routing.refresh_secs.max(1),
        ));
    }
    if was.registrar.cache_ttl_secs != now.registrar.cache_ttl_secs {
        if let Some(registrar) = &parts.registrar {
            registrar.set_registration_cache_ttl(std::time::Duration::from_secs(
                now.registrar.cache_ttl_secs,
            ));
        }
    }
    if was.storage.max_replica_lag_secs != now.storage.max_replica_lag_secs {
        parts.replica.set_max_lag(std::time::Duration::from_secs(
            now.storage.max_replica_lag_secs,
        ));
    }
}

/// `[push]` as this node runs it (the stored apps over the file's) given to
/// the sender and the registrar. A sender that cannot be made leaves the
/// one before, and the registrar as it was, so a bad key never stops a node.
async fn apply_push(
    push_apps: &fcp_core::push::PushApps,
    config: &CallManagerConfig,
    handler: &fcp_sip::handler::SipMessageHandler,
    registrar: Option<&fcp_sip::registrar::FcpRegistrar>,
    storage: &Arc<fcp_core::DynStorage>,
) {
    let push = push_apps.effective(config.push.as_ref());
    match &push {
        Some(p) => match crate::build_push_sender(p, storage).await {
            Ok(sender) => handler.set_push(Some(sender)),
            Err(e) => {
                warn!(error = %e, "[push] not applied; the sender before stays");
                return;
            }
        },
        None => handler.set_push(None),
    }
    if let Some(registrar) = registrar {
        registrar.set_push(push);
    }
}
