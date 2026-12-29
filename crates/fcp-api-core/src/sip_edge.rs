//! The transport a phone app is told to register over
//! (`docs/NAT_AND_TLS.md` §3.2, phase T2a).
//!
//! `[api.provisioning] sip_transport` when an operator set it. Unset, TLS
//! when a call manager or standalone registrar of this deployment that is
//! up says it presents a certificate on its SIP listener (its service
//! beacon's `sip` certificate, `docs/SERVICES.md`), and UDP otherwise.
//! What the service records say is looked at no more than once every
//! fifteen seconds, the beacon's interval.

use fcp_core::service_registry::ServiceInstanceStore;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a look at the service records is believed.
const BELIEVED_FOR: Duration = Duration::from_secs(15);

/// The kinds that take phones' registrations.
const REGISTRARS: [&str; 2] = ["call_manager", "registrar"];

/// The name a SIP listener's TLS identity reports its certificate under
/// (`fcp_sip::listener`).
const SIP_IDENTITY: &str = "sip";

/// Whether a registrar here takes TLS, from the admin's service records.
#[derive(Clone, Default)]
pub struct SipEdge {
    store: Option<Arc<dyn ServiceInstanceStore>>,
    seen: Arc<Mutex<Option<(Instant, bool)>>>,
}

impl SipEdge {
    pub fn new(store: Arc<dyn ServiceInstanceStore>) -> Self {
        Self {
            store: Some(store),
            seen: Arc::default(),
        }
    }

    /// The transport to tell an app: the configured one, else `tls` when a
    /// registrar here presents a certificate, else `udp`.
    pub async fn transport(&self, config: &fcp_core::ApiProvisioningConfig) -> String {
        if let Some(t) = config.configured_transport() {
            return t.to_string();
        }
        if self.tls_offered().await {
            "tls".to_string()
        } else {
            "udp".to_string()
        }
    }

    /// Whether an up call manager or registrar of this deployment (not a
    /// site's) presents a certificate on its SIP listener.
    pub async fn tls_offered(&self) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        if let Some((at, offered)) = *self.seen.lock().unwrap_or_else(|e| e.into_inner()) {
            if at.elapsed() < BELIEVED_FOR {
                return offered;
            }
        }
        let offered = match store.list_service_instances().await {
            Ok(instances) => instances.iter().any(|i| {
                i.up && i.site_id.is_none()
                    && REGISTRARS.contains(&i.kind.as_str())
                    && presents_sip_certificate(&i.last)
            }),
            Err(e) => {
                tracing::warn!(error = %e, "Cannot read the service records for the SIP transport");
                false
            }
        };
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), offered));
        offered
    }
}

/// Whether a service's last beacon lists its SIP listener's certificate.
fn presents_sip_certificate(last: &serde_json::Value) -> bool {
    last.get("certificates")
        .and_then(|c| c.as_array())
        .is_some_and(|certs| {
            certs
                .iter()
                .any(|c| c.get("name").and_then(|n| n.as_str()) == Some(SIP_IDENTITY))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use fcp_core::service_registry::ServiceInstance;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::SystemTime;

    #[derive(Default)]
    struct Records {
        instances: Vec<ServiceInstance>,
        reads: AtomicUsize,
    }

    #[async_trait]
    impl ServiceInstanceStore for Records {
        async fn list_service_instances(&self) -> anyhow::Result<Vec<ServiceInstance>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(self.instances.clone())
        }
        async fn put_service_instance(&self, _: &ServiceInstance) -> anyhow::Result<()> {
            Ok(())
        }
        async fn delete_service_instance(&self, _: Option<&str>, _: &str) -> anyhow::Result<bool> {
            Ok(false)
        }
        async fn forget_service_instances_down_before(&self, _: SystemTime) -> anyhow::Result<u64> {
            Ok(0)
        }
    }

    fn instance(kind: &str, site: Option<&str>, up: bool, certs: &[&str]) -> ServiceInstance {
        let certificates: Vec<_> = certs
            .iter()
            .map(|n| json!({"name": n, "subject": "CN=pbx", "not_after": 0}))
            .collect();
        ServiceInstance {
            id: format!("{kind}-1"),
            site_id: site.map(str::to_string),
            kind: kind.to_string(),
            host: "h".to_string(),
            version: "0".to_string(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            up,
            down_since: None,
            stopped: false,
            last: json!({ "certificates": certificates }),
        }
    }

    async fn told(instances: Vec<ServiceInstance>, configured: Option<&str>) -> String {
        let edge = SipEdge::new(Arc::new(Records {
            instances,
            ..Default::default()
        }));
        let config = fcp_core::ApiProvisioningConfig {
            sip_transport: configured.map(str::to_string),
            ..Default::default()
        };
        edge.transport(&config).await
    }

    #[tokio::test]
    async fn an_app_is_told_tls_when_a_registrar_here_presents_a_certificate() {
        let tls = instance("call_manager", None, true, &["sip", "http"]);
        assert_eq!(told(vec![tls.clone()], None).await, "tls");
        assert_eq!(
            told(vec![instance("registrar", None, true, &["sip"])], None).await,
            "tls"
        );
        // An operator's choice stands.
        assert_eq!(told(vec![tls], Some("udp")).await, "udp");
        // No certificate on the SIP listener, a node that is down, a site's
        // node, or another kind of service: UDP.
        for other in [
            instance("call_manager", None, true, &["http"]),
            instance("call_manager", None, false, &["sip"]),
            instance("call_manager", Some("site-1"), true, &["sip"]),
            instance("sbc", None, true, &["sip"]),
        ] {
            assert_eq!(told(vec![other], None).await, "udp");
        }
        assert_eq!(
            SipEdge::default().transport(&Default::default()).await,
            "udp"
        );
    }

    #[tokio::test]
    async fn the_records_are_read_once_per_beacon_interval() {
        let records = Arc::new(Records {
            instances: vec![instance("call_manager", None, true, &["sip"])],
            ..Default::default()
        });
        let edge = SipEdge::new(records.clone());
        assert!(edge.tls_offered().await);
        assert!(edge.clone().tls_offered().await);
        assert_eq!(records.reads.load(Ordering::SeqCst), 1);
    }
}
