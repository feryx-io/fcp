//! Thresholds the admin judges the beacons against (`docs/SNMP.md` §2.4):
//! each service's process resources and the certificates it holds. What
//! was told is kept in the database (`threshold_notices`), so a crossing is
//! said once, its return once, and an admin that takes over the sweep
//! clears what the last one raised.

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fcp_core::service_health::{
    CertificateLevel, LoadThreshold, Resource, ServiceRecord, TrunkOutcome,
};
use fcp_core::service_registry::ThresholdNotice;
use fcp_events::{PlatformEvent, SystemEvent};
use serde_json::json;
use tracing::{info, warn};

use super::ServiceRegistry;
use crate::config::AlarmsConfig;

/// A thing judged, by its key's parts.
enum Judged<'a> {
    Load {
        site: &'a str,
        service: &'a str,
        key: &'a str,
    },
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

fn load_key(site: &str, service: &str, key: &str) -> String {
    format!("load/{site}/{service}/{key}")
}

/// The platform's registrations, Redis's memory, a trunk: not a service's.
const REGISTRATIONS: &str = "registrations";
const REDIS: &str = "redis";

fn trunk_key(trunk: &str) -> String {
    format!("trunk/{trunk}")
}

fn certificate_key(site: &str, service: &str, name: &str, path: &str) -> String {
    format!("certificate/{site}/{service}/{name}/{path}")
}

fn parse_key(key: &str) -> Option<Judged<'_>> {
    if let Some(rest) = key.strip_prefix("load/") {
        let mut p = rest.splitn(3, '/');
        return Some(Judged::Load {
            site: p.next()?,
            service: p.next()?,
            key: p.next()?,
        });
    }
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

/// How often trunks' calls are counted.
const TRUNKS_EVERY: Duration = Duration::from_secs(60);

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
            self.judge_load(&site, &record, alarms, now, &mut notices)
                .await?;
        }
        self.judge_registrations(alarms, now, &mut notices).await?;
        self.judge_trunks(alarms, now, &mut notices).await?;
        // What was raised for a service no longer known (forgotten by an
        // operator) is cleared, so no manager keeps it.
        let gone: Vec<(String, ThresholdNotice)> = notices
            .iter()
            .filter(|(key, _)| match parse_key(key) {
                Some(Judged::Process { site, service, .. })
                | Some(Judged::Load { site, service, .. })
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

    async fn judge_load(
        &self,
        site: &str,
        record: &ServiceRecord,
        alarms: &AlarmsConfig,
        now: SystemTime,
        notices: &mut BTreeMap<String, ThresholdNotice>,
    ) -> anyhow::Result<()> {
        // What it reports now, and what was raised for keys it reports no
        // more or whose rule went.
        let prefix = format!("load/{site}/{}/", record.id);
        let mut keys: Vec<String> = record.load.keys().cloned().collect();
        for k in notices.range(prefix.clone()..).map(|(k, _)| k) {
            let Some(key) = k.strip_prefix(&prefix) else {
                break;
            };
            if !keys.iter().any(|x| x == key) {
                keys.push(key.to_string());
            }
        }
        for key in keys {
            let nkey = load_key(site, &record.id, &key);
            let told = notices.get(&nkey).cloned();
            let rule = LoadThreshold::find(&alarms.load, &record.kind, &key);
            let value = record.load.get(&key).copied();
            match (told, rule, value) {
                (None, Some(rule), Some(value)) if value > rule.above => {
                    let since = *self.over.lock().unwrap().entry(nkey.clone()).or_insert(now);
                    if now.duration_since(since).unwrap_or_default()
                        < Duration::from_secs(rule.for_secs)
                    {
                        continue;
                    }
                    self.over.lock().unwrap().remove(&nkey);
                    warn!(service_id = %record.id, key = %key, value, threshold = rule.above, "A service's load is over its threshold");
                    let notice = ThresholdNotice {
                        level: "high".into(),
                        detail: json!({ "kind": record.kind, "host": record.host,
                                        "threshold": rule.above }),
                    };
                    self.store.note_threshold(&nkey, Some(&notice)).await?;
                    notices.insert(nkey, notice);
                    let _ = self
                        .events
                        .publish(PlatformEvent::System(SystemEvent::LoadHigh {
                            service_id: record.id.clone(),
                            kind: record.kind.clone(),
                            host: record.host.clone(),
                            site_id: site_of(site),
                            key,
                            value,
                            threshold: rule.above,
                            timestamp: now,
                        }))
                        .await;
                }
                (None, _, _) => {
                    self.over.lock().unwrap().remove(&nkey);
                }
                (Some(notice), Some(rule), Some(value)) => {
                    if value == 0 || Resource::normal(value, rule.above, rule.hysteresis_percent) {
                        self.clear(&nkey, &notice, Some(value), now).await?;
                        notices.remove(&nkey);
                    }
                }
                // Its rule went, or the service reports the key no more.
                (Some(notice), _, value) => {
                    self.clear(&nkey, &notice, value, now).await?;
                    notices.remove(&nkey);
                }
            }
        }
        Ok(())
    }

    /// The platform's registrations against the most seen within the
    /// window: a fall by more than `drop_percent` is said, and its end once
    /// they are back within half of it.
    async fn judge_registrations(
        &self,
        alarms: &AlarmsConfig,
        now: SystemTime,
        notices: &mut BTreeMap<String, ThresholdNotice>,
    ) -> anyhow::Result<()> {
        let t = alarms.registrations;
        let told = notices.get(REGISTRATIONS).cloned();
        if t.drop_percent == 0 {
            self.registrations.lock().unwrap().clear();
            if let Some(notice) = told {
                self.clear_registrations(&notice, None, now).await?;
                notices.remove(REGISTRATIONS);
            }
            return Ok(());
        }
        let Some(count) = self.store.registrations_now().await? else {
            return Ok(());
        };
        let most = {
            let mut seen = self.registrations.lock().unwrap();
            seen.push_back((now, count));
            let window = Duration::from_secs(t.window_secs.max(1));
            while seen
                .front()
                .is_some_and(|(at, _)| now.duration_since(*at).unwrap_or_default() > window)
            {
                seen.pop_front();
            }
            seen.iter().map(|(_, n)| *n).max().unwrap_or(count)
        };
        match told {
            None => {
                if most < t.min_registrations.max(1) {
                    return Ok(());
                }
                let lost = most.saturating_sub(count).saturating_mul(100) / most;
                if lost <= t.drop_percent {
                    return Ok(());
                }
                warn!(before = most, now = count, lost, "Registrations fell");
                let notice = ThresholdNotice {
                    level: "high".into(),
                    detail: json!({ "before": most }),
                };
                self.store
                    .note_threshold(REGISTRATIONS, Some(&notice))
                    .await?;
                notices.insert(REGISTRATIONS.into(), notice);
                let _ = self
                    .events
                    .publish(PlatformEvent::System(SystemEvent::RegistrationsDropped {
                        before: most,
                        now: count,
                        dropped_percent: lost,
                        timestamp: now,
                    }))
                    .await;
            }
            Some(notice) => {
                let before = notice
                    .detail
                    .get("before")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                // Back within half the threshold of what they were.
                let back = before.saturating_mul(200 - t.drop_percent.min(100)) / 200;
                if count >= back {
                    self.clear_registrations(&notice, Some(count), now).await?;
                    notices.remove(REGISTRATIONS);
                }
            }
        }
        Ok(())
    }

    async fn clear_registrations(
        &self,
        notice: &ThresholdNotice,
        count: Option<u64>,
        now: SystemTime,
    ) -> anyhow::Result<()> {
        self.store.note_threshold(REGISTRATIONS, None).await?;
        info!(now = ?count, "Registrations are back");
        let _ = self
            .events
            .publish(PlatformEvent::System(SystemEvent::RegistrationsRecovered {
                before: notice
                    .detail
                    .get("before")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                now: count.unwrap_or(0),
                timestamp: now,
            }))
            .await;
        Ok(())
    }

    /// Each trunk's failing calls over the window, once a minute.
    async fn judge_trunks(
        &self,
        alarms: &AlarmsConfig,
        now: SystemTime,
        notices: &mut BTreeMap<String, ThresholdNotice>,
    ) -> anyhow::Result<()> {
        {
            let mut last = self.trunks_at.lock().unwrap();
            if now.duration_since(*last).unwrap_or(Duration::MAX) < TRUNKS_EVERY {
                return Ok(());
            }
            *last = now;
        }
        let t = alarms.trunks;
        let outcomes = if t.failure_percent == 0 {
            Vec::new()
        } else {
            self.store
                .trunk_outcomes(now - Duration::from_secs(t.window_secs), t.min_calls)
                .await?
        };
        let mut seen: HashSet<String> = HashSet::new();
        for o in &outcomes {
            let key = trunk_key(&o.trunk_id);
            seen.insert(key.clone());
            let percent = o.failed.saturating_mul(100) / o.calls.max(1);
            let told = notices.get(&key).cloned();
            match told {
                None if percent > t.failure_percent => {
                    warn!(trunk = %o.trunk_name, calls = o.calls, failed = o.failed, "A trunk's calls are failing");
                    let notice = ThresholdNotice {
                        level: "high".into(),
                        detail: json!({ "trunk_name": o.trunk_name,
                                        "trunk_tenant_id": o.tenant_id,
                                        "threshold": t.failure_percent }),
                    };
                    self.store.note_threshold(&key, Some(&notice)).await?;
                    notices.insert(key, notice);
                    let _ = self
                        .events
                        .publish(PlatformEvent::System(SystemEvent::TrunkFailuresHigh {
                            trunk_id: o.trunk_id.clone(),
                            trunk_name: o.trunk_name.clone(),
                            trunk_tenant_id: o.tenant_id.clone(),
                            calls: o.calls,
                            failed: o.failed,
                            failed_percent: percent,
                            threshold: t.failure_percent,
                            timestamp: now,
                        }))
                        .await;
                }
                Some(notice)
                    if Resource::normal(percent, t.failure_percent, 20)
                        || t.failure_percent == 0 =>
                {
                    self.clear_trunk(&key, &notice, Some(o), now).await?;
                    notices.remove(&key);
                }
                _ => {}
            }
        }
        // Raised and now with too few calls to judge, or off: over.
        let quiet: Vec<(String, ThresholdNotice)> = notices
            .range(String::from("trunk/")..)
            .take_while(|(k, _)| k.starts_with("trunk/"))
            .filter(|(k, _)| !seen.contains(*k))
            .map(|(k, n)| (k.clone(), n.clone()))
            .collect();
        for (key, notice) in quiet {
            self.clear_trunk(&key, &notice, None, now).await?;
            notices.remove(&key);
        }
        Ok(())
    }

    async fn clear_trunk(
        &self,
        key: &str,
        notice: &ThresholdNotice,
        outcome: Option<&TrunkOutcome>,
        now: SystemTime,
    ) -> anyhow::Result<()> {
        self.store.note_threshold(key, None).await?;
        let d = |k: &str| {
            notice
                .detail
                .get(k)
                .and_then(|v| v.as_str())
                .map(String::from)
        };
        let (calls, failed) = outcome.map(|o| (o.calls, o.failed)).unwrap_or((0, 0));
        let _ = self
            .events
            .publish(PlatformEvent::System(SystemEvent::TrunkFailuresNormal {
                trunk_id: key.trim_start_matches("trunk/").to_string(),
                trunk_name: d("trunk_name").unwrap_or_default(),
                trunk_tenant_id: d("trunk_tenant_id"),
                calls,
                failed,
                failed_percent: failed.saturating_mul(100) / calls.max(1),
                threshold: notice
                    .detail
                    .get("threshold")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                timestamp: now,
            }))
            .await;
        Ok(())
    }

    /// The cluster's Redis against `redis_memory_percent` of its
    /// `maxmemory`: `used` and `max` from `INFO memory`, `max` 0 when it has
    /// none (not judged).
    pub async fn judge_redis_memory(
        &self,
        used: u64,
        max: u64,
        alarms: &AlarmsConfig,
        now: SystemTime,
    ) -> anyhow::Result<()> {
        let told = self.store.threshold_notices().await?.remove(REDIS);
        let threshold = alarms.redis_memory_percent;
        let percent = (max > 0).then(|| used.saturating_mul(100) / max);
        let high = |p: u64| SystemEvent::RedisMemoryHigh {
            used_bytes: used,
            max_bytes: max,
            used_percent: p,
            threshold,
            timestamp: now,
        };
        match (told, percent) {
            (None, Some(p)) if threshold > 0 && p > threshold => {
                warn!(used, max, "Redis's memory is over its threshold");
                let notice = ThresholdNotice {
                    level: "high".into(),
                    detail: json!({ "threshold": threshold }),
                };
                self.store.note_threshold(REDIS, Some(&notice)).await?;
                let _ = self.events.publish(PlatformEvent::System(high(p))).await;
            }
            (Some(_), p)
                if threshold == 0 || p.is_none_or(|p| Resource::normal(p, threshold, 10)) =>
            {
                self.store.note_threshold(REDIS, None).await?;
                let _ = self
                    .events
                    .publish(PlatformEvent::System(SystemEvent::RedisMemoryNormal {
                        used_bytes: used,
                        max_bytes: max,
                        used_percent: p.unwrap_or(0),
                        threshold,
                        timestamp: now,
                    }))
                    .await;
            }
            _ => {}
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
            Some(Judged::Load { site, service, key }) => SystemEvent::LoadNormal {
                service_id: service.into(),
                kind: d("kind"),
                host: d("host"),
                site_id: site_of(site),
                key: key.into(),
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
        registrations: Mutex<Option<u64>>,
        trunks: Mutex<Vec<TrunkOutcome>>,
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
        async fn registrations_now(&self) -> anyhow::Result<Option<u64>> {
            Ok(*self.registrations.lock().unwrap())
        }
        async fn trunk_outcomes(
            &self,
            _: SystemTime,
            min_calls: u64,
        ) -> anyhow::Result<Vec<TrunkOutcome>> {
            Ok(self
                .trunks
                .lock()
                .unwrap()
                .iter()
                .filter(|t| t.calls >= min_calls)
                .cloned()
                .collect())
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

    fn with_load(load: &[(&str, u64)]) -> ServiceRecord {
        let mut r = record(0, vec![]);
        r.kind = "jobs".into();
        r.load = load.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        r
    }

    #[tokio::test]
    async fn a_load_key_over_its_rule_is_said_once_and_normal_once() {
        let (store, told, registry) = registry();
        let mut alarms = AlarmsConfig::default();
        alarms.process.cpu_percent = 0;
        // jobs_queued over 10,000 for 120 s; any dead letter at once.
        put(
            &store,
            None,
            &with_load(&[("jobs_queued", 20_000), ("cdr_dead_letters", 0)]),
            true,
        );
        registry.watch_thresholds(&alarms, at(0)).await.unwrap();
        assert!(told.take().is_empty());
        put(
            &store,
            None,
            &with_load(&[("jobs_queued", 20_000), ("cdr_dead_letters", 3)]),
            true,
        );
        registry.watch_thresholds(&alarms, at(60)).await.unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["type"], "system.load_high");
        assert_eq!(said[0]["data"]["key"], "cdr_dead_letters");
        assert_eq!(said[0]["data"]["threshold"], 0);
        registry.watch_thresholds(&alarms, at(130)).await.unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["data"]["key"], "jobs_queued");
        // The dead letters gone and the queue under 9,000: both normal.
        put(
            &store,
            None,
            &with_load(&[("jobs_queued", 8_000), ("cdr_dead_letters", 0)]),
            true,
        );
        registry.watch_thresholds(&alarms, at(190)).await.unwrap();
        let mut said = told.types();
        said.sort();
        assert_eq!(said, vec!["system.load_normal", "system.load_normal"]);
        // A kind's own rule wins; a key with no rule is not judged; a key
        // it reports no more is cleared.
        alarms.load.push(LoadThreshold {
            key: "jobs_queued".into(),
            kind: Some("jobs".into()),
            above: 100,
            for_secs: 0,
            hysteresis_percent: 10,
        });
        alarms
            .load
            .retain(|r| !(r.key == "jobs_queued" && r.above == 10_000));
        put(
            &store,
            None,
            &with_load(&[("jobs_queued", 500), ("unjudged", 9)]),
            true,
        );
        registry.watch_thresholds(&alarms, at(250)).await.unwrap();
        assert_eq!(told.types(), vec!["system.load_high"]);
        put(&store, None, &with_load(&[]), true);
        registry.watch_thresholds(&alarms, at(310)).await.unwrap();
        assert_eq!(told.types(), vec!["system.load_normal"]);
    }

    #[tokio::test]
    async fn registrations_falling_at_once_are_said_and_their_return() {
        let (store, told, registry) = registry();
        let mut alarms = AlarmsConfig::default();
        alarms.process.cpu_percent = 0;
        let count = |n| *store.registrations.lock().unwrap() = Some(n);
        // Under the minimum: a fall is not said.
        count(40);
        registry.watch_thresholds(&alarms, at(0)).await.unwrap();
        count(0);
        registry.watch_thresholds(&alarms, at(5)).await.unwrap();
        assert!(told.take().is_empty());
        // 1,000 then 600 within the minute: 40% lost.
        count(1_000);
        registry.watch_thresholds(&alarms, at(100)).await.unwrap();
        count(600);
        registry.watch_thresholds(&alarms, at(130)).await.unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["type"], "system.registrations_dropped");
        assert_eq!(said[0]["data"]["before"], 1_000);
        assert_eq!(said[0]["data"]["dropped_percent"], 40);
        // A slow climb to 800 is not back; 850 (within half of 30%) is.
        count(800);
        registry.watch_thresholds(&alarms, at(200)).await.unwrap();
        assert!(told.take().is_empty());
        count(850);
        registry.watch_thresholds(&alarms, at(260)).await.unwrap();
        assert_eq!(told.types(), vec!["system.registrations_recovered"]);
        // A slow fall, each minute under the threshold, is not said.
        for (i, n) in [800, 700, 600, 500].into_iter().enumerate() {
            count(n);
            registry
                .watch_thresholds(&alarms, at(400 + 70 * i as u64))
                .await
                .unwrap();
        }
        assert!(told.take().is_empty());
    }

    #[tokio::test]
    async fn a_trunk_failing_is_said_once_a_minute_at_most() {
        let (store, told, registry) = registry();
        let mut alarms = AlarmsConfig::default();
        alarms.process.cpu_percent = 0;
        let outcome = |calls, failed| TrunkOutcome {
            trunk_id: "trunk-7".into(),
            trunk_name: "carrier-a".into(),
            tenant_id: Some("t1".into()),
            calls,
            failed,
        };
        *store.trunks.lock().unwrap() = vec![outcome(40, 30)];
        registry.watch_thresholds(&alarms, at(0)).await.unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["type"], "system.trunk_failures_high");
        assert_eq!(said[0]["data"]["failed_percent"], 75);
        assert_eq!(said[0]["data"]["trunk_name"], "carrier-a");
        // Better within the minute: not looked at yet.
        *store.trunks.lock().unwrap() = vec![outcome(40, 2)];
        registry.watch_thresholds(&alarms, at(30)).await.unwrap();
        assert!(told.take().is_empty());
        registry.watch_thresholds(&alarms, at(61)).await.unwrap();
        assert_eq!(told.types(), vec!["system.trunk_failures_normal"]);
        // Raised, then too few calls to judge: over.
        *store.trunks.lock().unwrap() = vec![outcome(40, 30)];
        registry.watch_thresholds(&alarms, at(130)).await.unwrap();
        *store.trunks.lock().unwrap() = vec![outcome(5, 5)];
        registry.watch_thresholds(&alarms, at(200)).await.unwrap();
        assert_eq!(
            told.types(),
            vec!["system.trunk_failures_high", "system.trunk_failures_normal"]
        );
    }

    #[tokio::test]
    async fn redis_memory_is_judged_against_its_maxmemory() {
        let (_, told, registry) = registry();
        let alarms = AlarmsConfig::default();
        // No maxmemory: not judged.
        registry
            .judge_redis_memory(900, 0, &alarms, at(0))
            .await
            .unwrap();
        registry
            .judge_redis_memory(900, 1000, &alarms, at(5))
            .await
            .unwrap();
        registry
            .judge_redis_memory(950, 1000, &alarms, at(10))
            .await
            .unwrap();
        let said = told.take();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["type"], "system.redis_memory_high");
        assert_eq!(said[0]["data"]["used_percent"], 90);
        registry
            .judge_redis_memory(800, 1000, &alarms, at(15))
            .await
            .unwrap();
        assert!(told.take().is_empty(), "80% is within the hysteresis");
        registry
            .judge_redis_memory(700, 1000, &alarms, at(20))
            .await
            .unwrap();
        assert_eq!(told.types(), vec!["system.redis_memory_normal"]);
    }
}
