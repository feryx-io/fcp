//! Sign-in security in the admin (`docs/SIGN_IN_SECURITY.md` S2): the hub
//! the API reaches every node through (this admin's Redis), the settings
//! and rules handed to the nodes at start, and the recorder that writes
//! each block from Redis's stream into `sip_auth_blocks` — once, whichever
//! admin reads it first — and says so as `system.sip_source_blocked`.

use fcp_api_core::v1::sign_in_security::SignInSecurityHub;
use fcp_api_core::ApiState;
use fcp_cluster::auth_blocks;
use fcp_core::sign_in_security::{unix, SipBlockSettings, SourceRule};
use fcp_events::{PlatformEvent, SystemEvent};
use fcp_storage_redis::RedisStorage;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

/// How often the stream is read.
const RECORD_EVERY: Duration = Duration::from_secs(5);
/// Blocks recorded in one round, at most.
const RECORD_BATCH: usize = 200;
/// How long the history is kept (Q2).
const KEEP: Duration = Duration::from_secs(90 * 86_400);

/// The API's way to every node: this admin's Redis.
pub struct RedisHub(pub RedisStorage);

#[async_trait::async_trait]
impl SignInSecurityHub for RedisHub {
    async fn publish_settings(&self, sip: &SipBlockSettings) -> Result<(), String> {
        auth_blocks::write_settings(&self.0, sip).await.map(|_| ())
    }
    async fn publish_rules(&self, rules: &[SourceRule]) -> Result<(), String> {
        auth_blocks::write_rules(&self.0, rules).await.map(|_| ())
    }
    async fn unblock(&self, source: IpAddr) -> Result<(), String> {
        auth_blocks::unblock(&self.0, source).await
    }
    async fn blocked(&self) -> Result<Vec<(IpAddr, u64)>, String> {
        auth_blocks::blocked(&self.0).await
    }
}

/// Hand the stored settings and rules to every node now, then keep
/// recording blocks and sweeping old ones.
pub fn spawn(state: ApiState, redis: RedisStorage, publisher: Arc<dyn fcp_events::EventPublisher>) {
    tokio::spawn(async move {
        match fcp_api_core::v1::sign_in_security::publish_all(&state).await {
            Ok(()) => info!("Sign-in security: settings and rules handed to every node"),
            Err(e) => warn!(error = ?e, "Sign-in security: the settings could not be handed out"),
        }
        let mut tick = tokio::time::interval(RECORD_EVERY);
        let mut rounds: u64 = 0;
        let mut handed = held(&state).await;
        loop {
            tick.tick().await;
            // Changed in the database by another admin, or at a site by
            // its link from the cloud (S4): handed to the nodes again.
            let now = held(&state).await;
            if now.is_some() && now != handed {
                match fcp_api_core::v1::sign_in_security::publish_all(&state).await {
                    Ok(()) => {
                        info!("Sign-in security: changed settings or rules handed to every node");
                        handed = now;
                    }
                    Err(e) => warn!(error = ?e, "Sign-in security: a change was not handed out"),
                }
            }
            if let Err(e) = record(&state, &redis, publisher.as_ref()).await {
                warn!(error = %e, "Sign-in security: blocks not recorded this round");
            }
            rounds += 1;
            // Hourly: the history past its keep, and the rules re-handed in
            // case one has expired since.
            if rounds.is_multiple_of(720) {
                sweep(&state).await;
            }
        }
    });
}

/// Record the blocks the stream has after the last recorded one.
async fn record(
    state: &ApiState,
    redis: &RedisStorage,
    publisher: &dyn fcp_events::EventPublisher,
) -> Result<(), String> {
    let Some(store) = state
        .storage
        .as_ref()
        .and_then(|s| s.sign_in_security_store())
    else {
        return Ok(());
    };
    let after = store
        .last_recorded_stream_id()
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or_else(|| "0".to_string());
    for (stream_id, block) in auth_blocks::events(redis, &after, RECORD_BATCH).await? {
        let made = store
            .record_block(&stream_id, &block, None)
            .await
            .map_err(|e| e.to_string())?;
        if !made {
            continue;
        }
        let until =
            fcp_api_core::time::format_system_time(UNIX_EPOCH + Duration::from_secs(block.until));
        let _ = publisher
            .publish(PlatformEvent::System(SystemEvent::SipSourceBlocked {
                source: block.source.to_string(),
                node: block.node.clone(),
                site_id: None,
                failures: block.failures,
                usernames: block.usernames.clone(),
                until,
                timestamp: SystemTime::now(),
            }))
            .await;
        info!(
            source = %block.source,
            node = %block.node,
            failures = block.failures,
            "Sign-in security: a block recorded"
        );
    }
    Ok(())
}

/// The stored settings and rules, to notice a change by.
async fn held(state: &ApiState) -> Option<String> {
    let store = state.storage.as_ref()?.sign_in_security_store()?;
    let settings = store.get_sign_in_security().await.ok()?;
    let rules = store.list_source_rules().await.ok()?;
    serde_json::to_string(&(settings, rules)).ok()
}

async fn sweep(state: &ApiState) {
    let Some(store) = state
        .storage
        .as_ref()
        .and_then(|s| s.sign_in_security_store())
    else {
        return;
    };
    let before = unix(SystemTime::now()).saturating_sub(KEEP.as_secs());
    match store.sweep_blocks(before).await {
        Ok(0) => {}
        Ok(n) => info!(
            removed = n,
            "Sign-in security: blocks past 90 days forgotten"
        ),
        Err(e) => warn!(error = %e, "Sign-in security: the history was not swept"),
    }
    if let Err(e) = fcp_api_core::v1::sign_in_security::publish_all(state).await {
        warn!(error = ?e, "Sign-in security: the rules were not re-handed");
    }
}
