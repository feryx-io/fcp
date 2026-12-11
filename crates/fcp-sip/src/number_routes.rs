//! Numbers' destinations as a standalone IVR or voicemail server routes
//! them (`docs/CONFIGURATION_IN_DATABASE.md` C9f2).
//!
//! The IVR's `[flows] routes` and the voicemail server's `[voicemail]
//! routes` moved to the numbers they named: a number in `phone_numbers`
//! whose line binding is `ivr` (naming a flow) or `voicemail` (owned by the
//! mailbox's owner). Such a node reads every tenant's numbers of its kind in
//! its own task and never waits on them to start: its file's routes until
//! the first read lands (tried every five seconds), then the table's beside
//! them, read again every `every`. A number the table routes wins over the
//! file's route of that number; one whose binding goes is given back to the
//! file's route of it, or removed. A failed read keeps what was read last.
//!
//! The table's routes are the number in E.164 and its digits without the
//! `+`, as a carrier may present it.

use crate::flow_handler::FlowCallHandler;
use fcp_core::storage::{LineBindingStore, PhoneNumberStore, TenantStore};
use fcp_core::{BindingType, DynStorage, LineBinding, PhoneNumber};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

/// Every tenant's numbers whose line binding is of `binding_type`, each
/// with its binding.
pub async fn bound_numbers(
    storage: &DynStorage,
    binding_type: BindingType,
) -> fcp_core::Result<Vec<(LineBinding, PhoneNumber)>> {
    let mut out = Vec::new();
    for tenant in storage.list_tenants().await? {
        let bindings: Vec<LineBinding> = storage
            .list_line_bindings(&tenant.id)
            .await?
            .into_iter()
            .filter(|b| b.binding_type == binding_type)
            .collect();
        if bindings.is_empty() {
            continue;
        }
        let numbers: HashMap<_, _> = storage
            .list_phone_numbers(&tenant.id)
            .await?
            .into_iter()
            .map(|n| (n.id, n))
            .collect();
        for b in bindings {
            if let Some(n) = numbers.get(&b.phone_number_id) {
                out.push((b, n.clone()));
            }
        }
    }
    Ok(out)
}

/// The names a call for a number arrives under: its E.164 and its digits.
pub fn number_keys(e164: &str) -> Vec<String> {
    let mut keys = vec![e164.to_string()];
    if let Some(digits) = e164.strip_prefix('+') {
        keys.push(digits.to_string());
    }
    keys
}

/// The routes the table set on a node's flow handler, apart from its own.
#[derive(Debug, Default)]
pub struct TableRoutes {
    set: HashMap<String, String>,
}

impl TableRoutes {
    /// Route `wanted` (name → flow): new or changed ones added, ones gone
    /// given back to the file's route of that name or removed — only where
    /// the handler still routes them as the table did. Whether anything
    /// changed.
    pub async fn apply(
        &mut self,
        handler: &FlowCallHandler,
        wanted: HashMap<String, String>,
        file: &HashMap<String, String>,
    ) -> bool {
        for (did, flow) in &self.set {
            if wanted.contains_key(did) {
                continue;
            }
            if handler.get_flow_for_did(did).await.as_deref() != Some(flow.as_str()) {
                continue;
            }
            match file.get(did) {
                Some(theirs) => handler.add_route(did.clone(), theirs.clone()).await,
                None => {
                    handler.remove_route(did).await;
                }
            }
        }
        for (did, flow) in &wanted {
            if self.set.get(did) != Some(flow) {
                handler.add_route(did.clone(), flow.clone()).await;
            }
        }
        let changed = self.set != wanted;
        self.set = wanted;
        changed
    }
}

/// Keep `handler` routing the table's numbers as `read` finds them
/// (name → flow), beside `file`'s routes, in a task of its own.
pub fn spawn<F, Fut>(
    label: &'static str,
    handler: Arc<FlowCallHandler>,
    file: HashMap<String, String>,
    every: Duration,
    read: F,
) -> tokio::task::JoinHandle<()>
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = anyhow::Result<HashMap<String, String>>> + Send,
{
    tokio::spawn(async move {
        let mut table = TableRoutes::default();
        let mut read_once = false;
        let mut warned = false;
        loop {
            match read().await {
                Ok(wanted) => {
                    let routes = wanted.len();
                    if table.apply(&handler, wanted, &file).await || !read_once {
                        info!(routes, "{label}: numbers' destinations routed");
                    }
                    read_once = true;
                    warned = false;
                }
                Err(e) => {
                    if !warned {
                        warn!(error = %e, "{label}: numbers' destinations not read; routing what was read before (the file's until the first read)");
                        warned = true;
                    }
                }
            }
            let wait = if read_once {
                every
            } else {
                Duration::from_secs(5)
            };
            tokio::time::sleep(wait).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_routed_by_its_e164_and_its_digits() {
        assert_eq!(number_keys("+15551234567"), ["+15551234567", "15551234567"]);
        assert_eq!(number_keys("5000"), ["5000"]);
    }

    /// The table's routes win over the file's; one gone is given back to
    /// the file's or removed, and one routed since by something else is
    /// left alone.
    #[tokio::test]
    async fn the_tables_routes_lie_over_the_files() {
        let handler =
            FlowCallHandler::new(Arc::new(fcp_flow::InMemoryFlowStore::new()), None, None);
        let map = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        let file = map(&[("+1555", "file-flow"), ("+1666", "file-only")]);
        for (did, flow) in &file {
            handler.add_route(did.clone(), flow.clone()).await;
        }
        let mut table = TableRoutes::default();
        assert!(
            table
                .apply(
                    &handler,
                    map(&[("+1555", "table-flow"), ("+1777", "new")]),
                    &file
                )
                .await
        );
        let route = |d: &'static str| {
            let h = &handler;
            async move { h.get_flow_for_did(d).await }
        };
        assert_eq!(route("+1555").await.as_deref(), Some("table-flow"));
        assert_eq!(route("+1666").await.as_deref(), Some("file-only"));
        assert_eq!(route("+1777").await.as_deref(), Some("new"));
        assert!(
            !table
                .apply(
                    &handler,
                    map(&[("+1555", "table-flow"), ("+1777", "new")]),
                    &file
                )
                .await
        );
        // Routed since by the node's API: left alone when the table drops it.
        handler.add_route("+1777".into(), "api".into()).await;
        assert!(table.apply(&handler, HashMap::new(), &file).await);
        assert_eq!(route("+1555").await.as_deref(), Some("file-flow"));
        assert_eq!(route("+1777").await.as_deref(), Some("api"));
    }
}
