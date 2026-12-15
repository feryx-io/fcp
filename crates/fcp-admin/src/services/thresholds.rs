//! Thresholds the admin judges the beacons against (`docs/SNMP.md` §2.4):
//! each service's process resources and the certificates it holds. What
//! was told is kept in the database (`threshold_notices`), so a crossing is
//! said once, its return once, and an admin that takes over the sweep
//! clears what the last one raised.

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fcp_core::service_health::{CertificateLevel, Resource, ServiceRecord};
use fcp_core::service_registry::ThresholdNotice;
use fcp_events::{PlatformEvent, SystemEvent};
use serde_json::json;
use tracing::{info, warn};

use super::ServiceRegistry;
use crate::config::AlarmsConfig;

/// A thing judged, by its key's parts.
enum Judged<'a> {
    Process {
        site: &'a str,
        service: &'a str,
        resource: &'a str,
    },
    Certificate {
        site: &'a str,
        service: &'a str,
        name: &'a str,
        path: &'a str,
    },
}

fn process_key(site: &str, service: &str, resource: &str) -> String {
    format!("process/{site}/{service}/{resource}")
}

fn certificate_key(site: &str, service: &str, name: &str, path: &str) -> String {
    format!("certificate/{site}/{service}/{name}/{path}")
}

fn parse_key(key: &str) -> Option<Judged<'_>> {
    if let Some(rest) = key.strip_prefix("process/") {
        let mut p = rest.splitn(3, '/');
        return Some(Judged::Process {
            site: p.next()?,
            service: p.next()?,
            resource: p.next()?,
        });
    }
    let rest = key.strip_prefix("certificate/")?;
    let mut p = rest.splitn(4, '/');
    Some(Judged::Certificate {
        site: p.next()?,
        service: p.next()?,
        name: p.next()?,
        path: p.next()?,
    })
}

fn unix(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn site_of(site: &str) -> Option<String> {
    (!site.is_empty()).then(|| site.to_string())
}

impl ServiceRegistry {
    /// Judge every service that is up against `alarms`, and clear what was
    /// raised for a service since forgotten. Run by the admin holding the
    /// sweep's lock.
    pub async fn watch_thresholds(
        &self,
        alarms: &AlarmsConfig,
        now: SystemTime,
    ) -> anyhow::Result<()> {
        let instances = self.store.list_service_instances().await?;
        let mut notices = self.store.threshold_notices().await?;
        let mut known: HashSet<(String, String)> = HashSet::new();
        for i in &instances {
            let site = i.site_id.clone().unwrap_or_default();
            known.insert((site.clone(), i.id.clone()));
            if !i.up {
                continue;
            }
            let Ok(record) = serde_json::from_value::<ServiceRecord>(i.last.clone()) else {
                continue;
            };
            self.judge_process(&site, &record, alarms, now, &mut notices)
                .await?;
            self.judge_certificates(&site, &record, alarms, now, &mut notices)
                .await?;
        }
        // What was raised for a service no longer known (forgotten by an
        // operator) is cleared, so no manager keeps it.
        let gone: Vec<(String, ThresholdNotice)> = notices
            .iter()
            .filter(|(key, _)| match parse_key(key) {
                Some(Judged::Process { site, service, .. })
                | Some(Judged::Certificate { site, service, .. }) => {
                    !known.contains(&(site.to_string(), service.to_string()))
                }
                None => false,
            })
            .map(|(k, n)| (k.clone(), n.clone()))
            .collect();
        for (key, notice) in gone {
            self.clear(&key, &notice, None, now).await?;
            notices.remove(&key);
        }
        Ok(())
    }

    async fn judge_process(
        &self,
        site: &str,
        record: &ServiceRecord,
        alarms: &AlarmsConfig,
        now: SystemTime,
        notices: &mut BTreeMap<String, ThresholdNotice>,
    ) -> anyhow::Result<()> {
        let Some(usage) = &record.process else {
            return Ok(());
        };
        let t = alarms.process_for(&record.kind);
        for resource in Resource::ALL {
            let key = process_key(site, &record.id, resource.name());
            let told = notices.get(&key).cloned();
            let judged = resource.judge(usage, &t);
            match (told, judged) {
                (None, Some((value, threshold))) if value > threshold => {
                    let since = *self.over.lock().unwrap().entry(key.clone()).or_insert(now);
                    if now.duration_since(since).unwrap_or_default()
                        < Duration::from_secs(t.for_secs)
                    {
                        continue;
                    }
                    self.over.lock().unwrap().remove(&key);
                    warn!(service_id = %record.id, resource = resource.name(), value, threshold, "A process is over its threshold");
                    let notice = ThresholdNotice {
                        level: "high".into(),
                        detail: json!({ "kind": record.kind, "host": record.host,
                                        "threshold": threshold }),
                    };
                    self.store.note_threshold(&key, Some(&notice)).await?;
                    notices.insert(key, notice);
                    let _ = self
                        .events
                        .publish(PlatformEvent::System(SystemEvent::ProcessResourceHigh {
                            service_id: record.id.clone(),
                            kind: record.kind.clone(),
                            host: record.host.clone(),
                            site_id: site_of(site),
                            resource: resource.name().into(),
                            value,
                            threshold,
                            timestamp: now,
                        }))
                        .await;
                }
                (None, _) => {
                    self.over.lock().unwrap().remove(&key);
                }
                (Some(notice), Some((value, threshold))) => {
                    if Resource::normal(value, threshold, t.hysteresis_percent) {
                        self.clear(&key, &notice, Some(value), now).await?;
                        notices.remove(&key);
                    }
                }
                // Turned off since it was raised: cleared.
                (Some(notice), None) => {
                    self.clear(&key, &notice, None, now).await?;
                    notices.remove(&key);
                }
            }
        }
        Ok(())
    }

    async fn judge_certificates(
        &self,
        site: &str,
        record: &ServiceRecord,
        alarms: &AlarmsConfig,
        now: SystemTime,
        notices: &mut BTreeMap<String, ThresholdNotice>,
    ) -> anyhow::Result<()> {
        let now_secs = unix(now);
        let mut held: HashSet<String> = HashSet::new();
        for c in &record.certificates {
            let path = c.path.clone().unwrap_or_default();
            let key = certificate_key(site, &record.id, &c.name, &path);
            held.insert(key.clone());
            let level = alarms.certificates.level(c.not_after, now_secs);
            let told = notices
                .get(&key)
                .map(|n| CertificateLevel::parse(&n.level))
                .unwrap_or(CertificateLevel::Ok);
            if level == told {
                continue;
            }
            if level == CertificateLevel::Ok {
                let notice = notices.remove(&key).expect("told");
                info!(service_id = %record.id, certificate = %c.name, "A certificate was renewed");
                self.clear(&key, &notice, Some(c.not_after), now).await?;
                continue;
            }
            let days_left = (c.not_after as i64 - now_secs as i64).div_euclid(86_400);
            warn!(service_id = %record.id, certificate = %c.name, level = level.name(), days_left, "A certificate nears its end");
            let notice = ThresholdNotice {
                level: level.name().into(),
                detail: json!({ "kind": record.kind, "host": record.host,
                                "subject": c.subject }),
            };
            self.store.note_threshold(&key, Some(&notice)).await?;
            notices.insert(key, notice);
            let _ = self
                .events
                .publish(PlatformEvent::System(SystemEvent::CertificateExpiring {
                    service_id: record.id.clone(),
                    kind: record.kind.clone(),
                    host: record.host.clone(),
                    site_id: site_of(site),
                    name: c.name.clone(),
                    path: c.path.clone(),
                    subject: c.subject.clone(),
                    level: level.name().into(),
                    not_after: UNIX_EPOCH + Duration::from_secs(c.not_after),
                    days_left,
                    timestamp: now,
                }))
                .await;
        }
        // A certificate raised that the service holds no more.
        let prefix = format!("certificate/{site}/{}/", record.id);
        let dropped: Vec<(String, ThresholdNotice)> = notices
            .range(prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&prefix))
            .filter(|(k, _)| !held.contains(*k))
            .map(|(k, n)| (k.clone(), n.clone()))
            .collect();
        for (key, notice) in dropped {
            self.clear(&key, &notice, None, now).await?;
            notices.remove(&key);
        }
        Ok(())
    }

    /// Say a raised thing is over, and forget it. `value` is the resource's
    /// value now, or the new certificate's `notAfter`.
    async fn clear(
        &self,
        key: &str,
        notice: &ThresholdNotice,
        value: Option<u64>,
        now: SystemTime,
    ) -> anyhow::Result<()> {
        self.store.note_threshold(key, None).await?;
        self.over.lock().unwrap().remove(key);
        let d = |k: &str| {
            notice
                .detail
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let event = match parse_key(key) {
            Some(Judged::Process {
                site,
                service,
                resource,
            }) => SystemEvent::ProcessResourceNormal {
                service_id: service.into(),
                kind: d("kind"),
                host: d("host"),
                site_id: site_of(site),
                resource: resource.into(),
                value: value.unwrap_or(0),
                threshold: notice
                    .detail
                    .get("threshold")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                timestamp: now,
            },
            Some(Judged::Certificate {
                site,
                service,
                name,
                path,
            }) => SystemEvent::CertificateRenewed {
                service_id: service.into(),
                kind: d("kind"),
                host: d("host"),
                site_id: site_of(site),
                name: name.into(),
                path: (!path.is_empty()).then(|| path.to_string()),
                not_after: value,
                timestamp: now,
            },
            None => return Ok(()),
        };
        let _ = self.events.publish(PlatformEvent::System(event)).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcp_core::service_health::{
        CertificateInfo, CertificateThresholds, ProcessThresholds, ProcessUsage, ServiceState,
    };
    use fcp_core::service_registry::{ServiceInstance, ServiceInstanceStore};
    use fcp_events::EventPublisher;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Mem {
        instances: Mutex<Vec<ServiceInstance>>,
        notices: Mutex<BTreeMap<String, ThresholdNotice>>,
    }

    #[async_trait::async_trait]
    impl ServiceInstanceStore for Mem {
        async fn list_service_instances(&self) -> anyhow::Result<Vec<ServiceInstance>> {
            Ok(self.instances.lock().unwrap().clone())
        }
        async fn put_service_instance(&self, i: &ServiceInstance) -> anyhow::Result<()> {
            let mut all = self.instances.lock().unwrap();
            all.retain(|x| !(x.id == i.id && x.site_id == i.site_id));
            all.push(i.clone());
            Ok(())
        }
        async fn delete_service_instance(&self, _: Option<&str>, id: &str) -> anyhow::Result<bool> {
            self.instances.lock().unwrap().retain(|x| x.id != id);
            Ok(true)
        }
        async fn forget_service_instances_down_before(&self, _: SystemTime) -> anyhow::Result<u64> {
            Ok(0)
        }
        async fn threshold_notices(&self) -> anyhow::Result<BTreeMap<String, ThresholdNotice>> {
            Ok(self.notices.lock().unwrap().clone())
        }
        async fn note_threshold(
            &self,
            key: &str,
            notice: Option<&ThresholdNotice>,
        ) -> anyhow::Result<()> {
            let mut n = self.notices.lock().unwrap();
            match notice {
                Some(x) => n.insert(key.to_string(), x.clone()),
                None => n.remove(key),
            };
            Ok(())
        }
    }

    #[derive(Default)]
    struct Told(Mutex<Vec<serde_json::Value>>);

    #[async_trait::async_trait]
    impl EventPublisher for Told {
        async fn publish(&self, event: PlatformEvent) -> anyhow::Result<()> {
            let v = serde_json::to_value(&event).unwrap();
            let mut v = serde_json::json!({ "data": v, "type": event.event_type_name() });
            self.0.lock().unwrap().push(v.take());
            Ok(())
        }
    }

    impl Told {
        fn take(&self) -> Vec<serde_json::Value> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
        fn types(&self) -> Vec<String> {
            self.take()
                .iter()
                .map(|v| v["type"].as_str().unwrap().to_string())
                .collect()
        }
    }

    fn record(cpu: u64, certificates: Vec<CertificateInfo>) -> ServiceRecord {
        ServiceRecord {
            id: "cm-1".into(),
            kind: "call_manager".into(),
            host: "docker-01".into(),
            version: "1".into(),
            started_at: 0,
            region: None,
            member: false,
            http_address: None,
            sip_address: None,
            public_url: None,
            state: ServiceState::Serving,
            checks: vec![],
            load: Default::default(),
            disks: vec![],
            process: Some(ProcessUsage {
                // Two CPUs: the share is half of this.
                cpu_percent: cpu * 2,
                cpus: 2,
                rss_bytes: 100,
                memory_limit_bytes: Some(1000),
                open_fds: 10,
                max_fds: Some(1024),
                threads: 20,
                tasks: 5,
                queue_depth: 0,
            }),
            certificates,
            beat_at: 0,
            settings: None,
            restarting: false,
        }
    }

    fn put(store: &Mem, site: Option<&str>, r: &ServiceRecord, up: bool) {
        let mut all = store.instances.lock().unwrap();
        all.retain(|x| x.id != r.id);
        all.push(ServiceInstance {
            id: r.id.clone(),
            site_id: site.map(String::from),
            kind: r.kind.clone(),
            host: r.host.clone(),
            version: "1".into(),
            first_seen: UNIX_EPOCH,
            last_seen: UNIX_EPOCH,
            up,
            down_since: None,
            stopped: false,
            last: serde_json::to_value(r).unwrap(),
        });
    }

    fn registry() -> (Arc<Mem>, Arc<Told>, ServiceRegistry) {
        let store = Arc::new(Mem::default());
        let told = Arc::new(Told::default());
        let r = ServiceRegistry::new(
            Arc::clone(&store) as Arc<dyn ServiceInstanceStore>,
            Arc::clone(&told) as Arc<dyn EventPublisher>,
        );
        (store, told, r)
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
    }

    #[tokio::test]
    async fn a_resource_over_long_enough_is_said_once_and_normal_once() {
        let (store, told, registry) = registry();
        let alarms = AlarmsConfig::default();
        // 95% of what it may use, but not yet for two minutes.
        put(&store, None, &record(95, vec![]), true);
        registry.watch_thresholds(&alarms, at(0)).await.unwrap();
        registry.watch_thresholds(&alarms, at(60)).await.unwrap();
        assert!(told.take().is_empty());
        // A dip under starts the wait again.
        put(&store, None, &record(50, vec![]), true);
        registry.watch_thresholds(&alarms, at(120)).await.unwrap();
        put(&store, None, &record(95, vec![]), true);
        registry.watch_thresholds(&alarms, at(180)).await.unwrap();
        registry.watch_thresholds(&alarms, at(240)).await.unwrap();
        assert!(told.take().is_empty());
        registry.watch_thresholds(&alarms, at(300)).await.unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1, "{said:?}");
        let e = &said[0]["data"];
        assert_eq!(said[0]["type"], "system.process_resource_high");
        assert_eq!(e["resource"], "cpu");
        assert_eq!(e["value"], 95);
        assert_eq!(e["threshold"], 90);
        // Still over: nothing more. Under the threshold but not under its
        // hysteresis (81): nothing.
        registry.watch_thresholds(&alarms, at(360)).await.unwrap();
        put(&store, None, &record(85, vec![]), true);
        registry.watch_thresholds(&alarms, at(420)).await.unwrap();
        assert!(told.take().is_empty());
        // Under it: normal, once, saying what the raise said.
        put(&store, None, &record(70, vec![]), true);
        registry.watch_thresholds(&alarms, at(480)).await.unwrap();
        registry.watch_thresholds(&alarms, at(540)).await.unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["type"], "system.process_resource_normal");
        assert_eq!(said[0]["data"]["host"], "docker-01");
        assert_eq!(said[0]["data"]["threshold"], 90);
        assert!(store.notices.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_kind_has_its_own_thresholds_and_a_threshold_turned_off_clears() {
        let (store, told, registry) = registry();
        let mut alarms = AlarmsConfig::default();
        alarms.process.for_secs = 0;
        alarms.process_by_kind.insert(
            "call_manager".into(),
            ProcessThresholds {
                cpu_percent: 99,
                for_secs: 0,
                ..Default::default()
            },
        );
        put(&store, None, &record(95, vec![]), true);
        registry.watch_thresholds(&alarms, at(0)).await.unwrap();
        assert!(told.take().is_empty(), "the kind's 99 applies");
        alarms.process_by_kind.clear();
        registry.watch_thresholds(&alarms, at(60)).await.unwrap();
        assert_eq!(told.types(), vec!["system.process_resource_high"]);
        alarms.process.cpu_percent = 0;
        registry.watch_thresholds(&alarms, at(120)).await.unwrap();
        assert_eq!(told.types(), vec!["system.process_resource_normal"]);
    }

    #[tokio::test]
    async fn a_certificate_is_said_at_each_level_and_when_renewed() {
        let (store, told, registry) = registry();
        let alarms = AlarmsConfig {
            certificates: CertificateThresholds::default(),
            ..Default::default()
        };
        let ends = unix(at(0)) + 40 * 86_400;
        let cert = |not_after| CertificateInfo {
            name: "sip-tls".into(),
            path: Some("/certs/sip.pem".into()),
            subject: "CN=sip.example.com".into(),
            not_after,
        };
        put(&store, Some("site-1"), &record(0, vec![cert(ends)]), true);
        registry.watch_thresholds(&alarms, at(0)).await.unwrap();
        assert!(told.take().is_empty(), "40 days left");
        // 30 days left: a warning; 7: major; ended: expired. Each once.
        for (day, level) in [
            (10, "warning"),
            (11, "warning"),
            (33, "major"),
            (41, "expired"),
        ] {
            registry
                .watch_thresholds(&alarms, at(day * 86_400))
                .await
                .unwrap();
            let said = told.take();
            if day == 11 {
                assert!(said.is_empty());
                continue;
            }
            assert_eq!(said.len(), 1, "day {day}: {said:?}");
            assert_eq!(said[0]["type"], "system.certificate_expiring");
            assert_eq!(said[0]["data"]["level"], level);
            assert_eq!(said[0]["data"]["site_id"], "site-1");
            assert_eq!(said[0]["data"]["subject"], "CN=sip.example.com");
        }
        assert_eq!(told.take().len(), 0, "nothing more while it stays expired");
        // Renewed: said once with the new end.
        let renewed = unix(at(41 * 86_400)) + 90 * 86_400;
        put(
            &store,
            Some("site-1"),
            &record(0, vec![cert(renewed)]),
            true,
        );
        registry
            .watch_thresholds(&alarms, at(41 * 86_400 + 60))
            .await
            .unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1);
        assert_eq!(said[0]["type"], "system.certificate_renewed");
        assert_eq!(said[0]["data"]["not_after"], renewed);
    }

    #[tokio::test]
    async fn what_a_service_held_or_was_forgotten_with_is_cleared() {
        let (store, told, registry) = registry();
        let mut alarms = AlarmsConfig::default();
        alarms.process.for_secs = 0;
        let expired = CertificateInfo {
            name: "http".into(),
            path: None,
            subject: "CN=x".into(),
            not_after: 1,
        };
        put(&store, None, &record(95, vec![expired]), true);
        registry.watch_thresholds(&alarms, at(0)).await.unwrap();
        let mut said = told.types();
        said.sort();
        assert_eq!(
            said,
            vec![
                "system.certificate_expiring",
                "system.process_resource_high"
            ]
        );
        // Down: judged no more, nothing cleared.
        put(&store, None, &record(0, vec![]), false);
        registry.watch_thresholds(&alarms, at(60)).await.unwrap();
        assert!(told.take().is_empty());
        // Back without the certificate: it is cleared.
        put(&store, None, &record(95, vec![]), true);
        registry.watch_thresholds(&alarms, at(120)).await.unwrap();
        assert_eq!(told.types(), vec!["system.certificate_renewed"]);
        // Forgotten: what it raised is cleared.
        store.delete_service_instance(None, "cm-1").await.unwrap();
        registry.watch_thresholds(&alarms, at(180)).await.unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1);
        assert_eq!(said[0]["type"], "system.process_resource_normal");
        assert_eq!(said[0]["data"]["kind"], "call_manager");
        assert!(store.notices.lock().unwrap().is_empty());
    }
}
