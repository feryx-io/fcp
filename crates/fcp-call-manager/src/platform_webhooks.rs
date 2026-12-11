//! The platform's webhooks this node posts its events to
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9f1): the enabled rows of
//! `webhook_endpoints` with no tenant, beside what its settings still hold
//! of `[events] webhooks` — the file's until they moved to the table at its
//! first start, none after (what the file still declares is drift). A
//! stored webhook wins over a file one to the same URL.
//!
//! The rows are read in the background, so a database away at start (the
//! lazy store, v0.25.773) never holds the node up: until the first read
//! succeeds the file's are posted to, and a failed read keeps what was last
//! read. They are read again on `system.config_changed`
//! (`platform_webhook`) where the node hears it, when the settings change,
//! and every `[trunk_routing] refresh_secs`. A webhook whose URL, filter or
//! secret changed is started again; one removed or disabled is stopped.

use crate::config::WebhookConfig;
use fcp_core::DynStorage;
use fcp_events::filter::EventType;
use fcp_events::{EventFilter, EventSubscriber, InMemoryEventBus};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tracing::{info, warn};

/// What the admin announces a change to the platform's webhooks as.
const ENTITY: &str = "platform_webhook";

/// The webhooks to post to: the stored ones, then the file's to URLs no
/// stored one has. Each keyed by what names it here.
fn wanted(
    stored: &[fcp_core::platform_webhook::PlatformWebhook],
    file: &[WebhookConfig],
) -> Vec<(String, WebhookConfig)> {
    let mut out: Vec<(String, WebhookConfig)> = stored
        .iter()
        .filter(|w| w.enabled)
        .map(|w| {
            (
                w.id.clone(),
                WebhookConfig {
                    url: w.url.clone(),
                    event_types: w.events.clone(),
                    secret: w.secret.clone(),
                },
            )
        })
        .collect();
    for hook in file {
        if !stored.iter().any(|w| w.url == hook.url) {
            out.push((format!("file:{}", hook.url), hook.clone()));
        }
    }
    out
}

/// Keep this node posting to the webhooks as they are.
pub fn spawn(
    event_bus: Arc<InMemoryEventBus>,
    storage: Arc<DynStorage>,
    mut file: fcp_settings::client::Settings<Vec<WebhookConfig>>,
    every: fcp_settings::client::Settings<u64>,
) {
    tokio::spawn(async move {
        let mut changes = match event_bus
            .subscribe(EventFilter::new().types(vec![EventType::System]))
            .await
        {
            Ok(stream) => Some(stream),
            Err(e) => {
                warn!(error = %e, "Platform webhooks: no change announcements; read on the backstop alone");
                None
            }
        };
        let mut stored: Vec<fcp_core::platform_webhook::PlatformWebhook> = Vec::new();
        let mut running: HashMap<String, (WebhookConfig, JoinHandle<()>)> = HashMap::new();
        loop {
            match storage.webhook_store().list_platform_webhooks().await {
                Ok(rows) => stored = rows,
                Err(e) => {
                    warn!(error = %e, "Platform webhooks not read; posting to the ones last read")
                }
            }
            let wanted = wanted(&stored, &file.get());
            running.retain(|key, (hook, task)| {
                let keep = wanted.iter().any(|(k, h)| {
                    k == key
                        && h.url == hook.url
                        && h.event_types == hook.event_types
                        && h.secret == hook.secret
                });
                if !keep {
                    task.abort();
                    info!(url = %hook.url, "Webhook dispatcher stopped");
                }
                keep
            });
            for (key, hook) in wanted {
                if running.contains_key(&key) {
                    continue;
                }
                let bus = Arc::clone(&event_bus);
                let run = hook.clone();
                let task = tokio::spawn(async move {
                    if let Err(e) = crate::run_webhook_dispatcher(bus, run).await {
                        tracing::error!(%e, "Webhook dispatcher task failed");
                    }
                });
                running.insert(key, (hook, task));
            }
            let backstop = Duration::from_secs((*every.get()).max(1));
            tokio::select! {
                _ = tokio::time::sleep(backstop) => {}
                _ = file.changed() => {}
                _ = announced(&mut changes) => {}
            }
        }
    });
}

/// Until the admin announces a change to the platform's webhooks; never,
/// with no announcements to hear.
async fn announced(changes: &mut Option<fcp_events::EventStream>) {
    let Some(stream) = changes else {
        return std::future::pending().await;
    };
    loop {
        match stream.next().await {
            Some(fcp_events::PlatformEvent::System(fcp_events::SystemEvent::ConfigChanged {
                entity_type,
                ..
            })) if entity_type == ENTITY => return,
            Some(_) => {}
            None => {
                *changes = None;
                return std::future::pending().await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_webhook_wins_over_the_files_to_its_url() {
        let mut stored = fcp_core::platform_webhook::PlatformWebhook::new("http://a.example/x");
        stored.events = vec!["call".into()];
        let mut off = fcp_core::platform_webhook::PlatformWebhook::new("http://c.example/x");
        off.enabled = false;
        let file = vec![
            WebhookConfig {
                url: "http://a.example/x".into(),
                event_types: vec![],
                secret: None,
            },
            WebhookConfig {
                url: "http://b.example/x".into(),
                event_types: vec!["queue".into()],
                secret: Some("s".into()),
            },
        ];
        let got = wanted(&[stored.clone(), off], &file);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, stored.id);
        assert_eq!(got[0].1.event_types, ["call"]);
        assert_eq!(got[1].0, "file:http://b.example/x");
    }
}
