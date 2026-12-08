//! The SBC's settings applied while it runs
//! (`docs/CONFIGURATION_IN_DATABASE.md` C6).
//!
//! The settings client hands over each change whole; restart keys in it are
//! still as the process started (the client holds them back and reports
//! them pending). What holds a part is told here when that part changed:
//! admission, the B2BUA's policy, the security rules and the sources exempt
//! from the per-source limit, the authentication block, the rate limiters,
//! the header rules, STIR/SHAKEN's verifier and signer, the trunk router's
//! LCR policy and the drain's wait. A part that cannot be made from the new
//! values is not applied, said, and the one before stays.
//!
//! The platform's trunks are the database's (C9a): when they change, what
//! is built from them is made again ([`spawn_trunk_watch`]) — the peer map
//! the header rules and STIR/SHAKEN go by, the header rules' engine, and
//! the quality tracker's trunks.

use std::sync::Arc;

use fcp_sbc_core::admission::AdmissionController;
use fcp_sbc_core::trunk_router::TrunkRouter;
use fcp_sbc_core::{HeaderManipulationEngine, SbcConfig, TrunkQualityTracker};
use serde::Serialize;
use tokio::sync::watch;
use tracing::{info, warn};

use crate::config::SbcDeployConfig;
use crate::enforcement::SbcEnforcementHandler;
use crate::slot::Slot;
use crate::stir_shaken::{StirSigner, StirVerifier};

/// Installs the sources exempt from the per-source SIP limit from
/// `[core.security] trusted_sources` and `[core.e911] trusted_edges`, with
/// the trunks, the bound sites and the cluster's members.
pub type InstallExemptions = Arc<dyn Fn(&SbcConfig) -> anyhow::Result<()> + Send + Sync>;

/// What the SBC holds that a change is applied to.
pub struct Parts {
    pub admission: Arc<AdmissionController>,
    pub handler: Arc<fcp_sip::handler::SipMessageHandler>,
    pub enforcement: Arc<SbcEnforcementHandler>,
    pub hmr: Slot<Option<Arc<HeaderManipulationEngine>>>,
    pub stir_verifier: Slot<Option<Arc<StirVerifier>>>,
    pub stir_signer: Slot<Option<Arc<StirSigner>>>,
    pub trunk_router: Arc<TrunkRouter>,
    /// The quality tracker made at the start (`[core.metrics]
    /// per_trunk_metrics` or LCR on then), which LCR filters by.
    pub quality: Option<Arc<TrunkQualityTracker>>,
    pub drain: Arc<fcp_sip::drain::Drain>,
    pub exemptions: InstallExemptions,
    /// What the SBC routes by: the header rules are made with its
    /// platform trunks.
    pub trunk_set: Arc<fcp_sbc_core::TrunkSet>,
}

/// The header rules' engine while `[core.header_manipulation]` is on, each
/// of `trunks` running the rules it names: the platform's stored rules
/// (`stored`, C9d) and the file's of other names.
pub fn header_engine(
    core: &SbcConfig,
    trunks: &[fcp_sbc_core::TrunkConfig],
    stored: &[fcp_sbc_core::hmr::HmrRule],
) -> Result<Option<Arc<HeaderManipulationEngine>>, String> {
    if !core.header_manipulation.enabled {
        return Ok(None);
    }
    HeaderManipulationEngine::new(&core.header_manipulation.with_stored(stored), trunks)
        .map(|engine| Some(Arc::new(engine)))
        .map_err(|e| format!("Failed to compile HMR rules: {e}"))
}

/// STIR/SHAKEN's verifier and signer while `[core.stir_shaken]` is on; the
/// signer only with a signing key.
#[allow(clippy::type_complexity)]
pub fn stir_parts(
    config: &fcp_sbc_core::stir_shaken::StirShakenConfig,
) -> Result<(Option<Arc<StirVerifier>>, Option<Arc<StirSigner>>), String> {
    if !config.enabled {
        return Ok((None, None));
    }
    let signer = StirSigner::new(config)
        .map_err(|e| format!("Failed to load STIR/SHAKEN signing key: {e}"))?
        .map(Arc::new);
    Ok((Some(Arc::new(StirVerifier::new(config))), signer))
}

/// `[core.rate_limit]` as sip-ratelimit's limiters.
pub fn rate_limiter_set(
    config: &fcp_sbc_core::RateLimitPolicyConfig,
) -> Result<sip_ratelimit::RateLimiterSet, String> {
    use sip_ratelimit::{RateLimitConfig, RateLimiterSet};

    if !config.enabled {
        return Ok(RateLimiterSet::disabled());
    }

    let make_config =
        |what: &str, entry: &fcp_sbc_core::RateLimitEntry| -> Result<RateLimitConfig, String> {
            if !entry.enabled {
                return Ok(RateLimitConfig::disabled());
            }
            let mut cfg = RateLimitConfig::new(entry.max_requests, entry.window_secs)
                .map_err(|e| format!("[core.rate_limit.per_ip.{what}] {e}"))?;
            if let Some(burst) = entry.burst_capacity {
                cfg = cfg
                    .with_burst_capacity(burst)
                    .map_err(|e| format!("[core.rate_limit.per_ip.{what}] burst_capacity: {e}"))?;
            }
            cfg = cfg.with_idle_timeout(config.idle_cleanup_secs);
            Ok(cfg.with_enabled(true))
        };

    Ok(RateLimiterSet::with_configs(
        make_config("auth_attempts", &config.per_ip.auth_attempts)?,
        make_config("register", &config.per_ip.register)?,
        make_config("invite", &config.per_ip.invite)?,
        // The connections bucket takes the options limit.
        make_config("options", &config.per_ip.options)?,
    ))
}

fn same<T: Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// Apply each change to what holds it, until the client is gone.
pub fn spawn(mut settings: watch::Receiver<Arc<SbcDeployConfig>>, parts: Parts) {
    tokio::spawn(async move {
        let mut was = settings.borrow_and_update().clone();
        while settings.changed().await.is_ok() {
            let now = settings.borrow_and_update().clone();
            apply(&parts, &was.core, &now.core);
            parts.drain.set_wait_secs(now.service.drain_wait_secs);
            was = now;
        }
    });
}

fn apply(parts: &Parts, was: &SbcConfig, now: &SbcConfig) {
    // [core.admission]: the limits, read per call.
    if !same(&was.admission, &now.admission) {
        match parts.admission.update_config(now.admission.clone()) {
            Ok(()) => info!("Admission limits changed"),
            Err(e) => warn!(error = %e, "[core.admission] not applied"),
        }
    }

    // [core.b2bua]: read per call from the handler.
    if !same(&was.b2bua, &now.b2bua) {
        parts.handler.set_b2bua_config(now.b2bua.clone());
        info!("B2BUA settings changed");
    }

    // [core.security]: the ACL's action, the size limit and the malformed
    // policy, read per message; the authentication block.
    if !same(&was.security, &now.security) {
        parts.enforcement.set_security(now.security.clone());
        if (
            was.security.max_auth_failures_per_source,
            was.security.auth_block_secs,
        ) != (
            now.security.max_auth_failures_per_source,
            now.security.auth_block_secs,
        ) {
            if let Some(control) = fcp_sip::auth_block::control() {
                control.configure(&fcp_core::sign_in_security::SipBlockSettings::from_toml(
                    now.security.max_auth_failures_per_source,
                    now.security.auth_block_secs,
                ));
            }
        }
        info!("Security settings changed");
    }

    // [core.e911]: the trusted edges and vouching, on the handler.
    if was.e911.trusted_edges != now.e911.trusted_edges {
        match fcp_sip::emergency::TrustedEdges::parse(&now.e911.trusted_edges) {
            Ok(edges) => parts.handler.set_trusted_edges(edges),
            Err(e) => warn!(error = %e, "[core.e911] trusted_edges not applied"),
        }
    }
    if was.e911.vouch_client_address != now.e911.vouch_client_address {
        parts
            .handler
            .set_client_address_vouching(now.e911.vouch_client_address);
    }

    // The sources exempt from the per-source limit.
    if was.security.trusted_sources != now.security.trusted_sources
        || was.e911.trusted_edges != now.e911.trusted_edges
    {
        if let Err(e) = (parts.exemptions)(now) {
            warn!(error = %e, "The exempt sources not applied");
        }
    }

    // [core.rate_limit]: the limiters made again; their counts start over.
    if !same(&was.rate_limit, &now.rate_limit) {
        match rate_limiter_set(&now.rate_limit) {
            Ok(set) => {
                parts.enforcement.set_rate_limiter(Arc::new(set));
                info!("Rate limits changed");
            }
            Err(e) => warn!(error = %e, "[core.rate_limit] not applied"),
        }
    }

    // [core.header_manipulation]: the engine made again with the platform's
    // trunks as they are, shared by ingress and egress.
    if !same(&was.header_manipulation, &now.header_manipulation) {
        match header_engine(
            now,
            &parts.trunk_set.platform_trunks(),
            &parts.trunk_set.header_rules(),
        ) {
            Ok(engine) => {
                info!(enabled = engine.is_some(), "Header manipulation changed");
                parts.hmr.set(engine);
            }
            Err(e) => warn!(error = %e, "[core.header_manipulation] not applied"),
        }
    }

    // [core.stir_shaken]: the verifier and the signer made again.
    if !same(&was.stir_shaken, &now.stir_shaken) {
        match stir_parts(&now.stir_shaken) {
            Ok((verifier, signer)) => {
                info!(
                    enabled = now.stir_shaken.enabled,
                    signing = signer.is_some(),
                    "STIR/SHAKEN changed"
                );
                parts.stir_verifier.set(verifier);
                parts.stir_signer.set(signer);
            }
            Err(e) => warn!(error = %e, "[core.stir_shaken] not applied"),
        }
    }

    // [core.lcr]: the router's policy (its routes are the file's).
    if !same(&was.lcr, &now.lcr) {
        if now.lcr.enabled && now.lcr.min_asr > 0.0 && parts.quality.is_none() {
            warn!(
                "[core.lcr] min_asr needs the trunk quality tracker, which is made at \
                 startup with per_trunk_metrics or LCR on: it applies from the next start"
            );
        }
        parts
            .trunk_router
            .set_lcr(now.lcr.clone(), parts.quality.clone());
        info!(enabled = now.lcr.enabled, "LCR changed");
    }
}

/// Make again what is built from the platform's trunks each time they or
/// the stored header rules change (C9a, C9d): the peer map, the header
/// rules' engine with the settings as they are then, and the quality
/// tracker's trunks.
pub fn spawn_trunk_watch(
    trunk_set: Arc<fcp_sbc_core::TrunkSet>,
    settings: watch::Receiver<Arc<SbcDeployConfig>>,
    peers: crate::peer_trunks::PeerSlot,
    hmr: Slot<Option<Arc<HeaderManipulationEngine>>>,
    quality: Option<Arc<TrunkQualityTracker>>,
) {
    let mut changes = trunk_set.subscribe();
    tokio::spawn(async move {
        // What changed before this started is made here once.
        changes.borrow_and_update();
        rebuild(&trunk_set, &settings, &peers, &hmr, quality.as_deref()).await;
        while changes.changed().await.is_ok() {
            changes.borrow_and_update();
            rebuild(&trunk_set, &settings, &peers, &hmr, quality.as_deref()).await;
        }
    });
}

async fn rebuild(
    trunk_set: &fcp_sbc_core::TrunkSet,
    settings: &watch::Receiver<Arc<SbcDeployConfig>>,
    peers: &crate::peer_trunks::PeerSlot,
    hmr: &Slot<Option<Arc<HeaderManipulationEngine>>>,
    quality: Option<&TrunkQualityTracker>,
) {
    let trunks = trunk_set.platform_trunks();
    let names: Vec<String> = trunks.iter().map(|t| t.name.clone()).collect();
    // Hosts given by name are resolved, which blocks.
    let made = {
        let trunks = trunks.clone();
        tokio::task::spawn_blocking(move || crate::peer_trunks::PeerTrunks::of(&trunks)).await
    };
    match made {
        Ok(map) => peers.set(Arc::new(map)),
        Err(e) => warn!(error = %e, "The trunks' peer addresses were not made again"),
    }
    let core = settings.borrow().core.clone();
    match header_engine(&core, &trunks, &trunk_set.header_rules()) {
        Ok(engine) => hmr.set(engine),
        Err(e) => warn!(error = %e, "[core.header_manipulation] not made again for the trunks"),
    }
    if let Some(quality) = quality {
        quality.track(&names);
    }
    info!(trunks = ?names, "The platform's trunks changed; what is built from them is made again");
}
