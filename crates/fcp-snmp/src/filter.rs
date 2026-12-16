//! A destination's filter (`docs/SNMP.md` §2.6) over a prepared event.

use fcp_core::snmp::SnmpFilter;

use crate::catalog::{self, Severity};
use crate::events::Prepared;

/// How severe, for a filter's minimum: critical highest, indeterminate
/// (and cleared) lowest.
pub fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Critical => 4,
        Severity::Major => 3,
        Severity::Minor => 2,
        Severity::Warning => 1,
        Severity::Indeterminate | Severity::Cleared => 0,
    }
}

fn rank_named(name: &str) -> u8 {
    match name {
        "critical" => 4,
        "major" => 3,
        "minor" => 2,
        "warning" => 1,
        _ => 0,
    }
}

/// Whether `pattern` (an event type, `family.*`, or a trap's name) names
/// what `prepared` is.
fn names(pattern: &str, prepared: &Prepared) -> bool {
    if let Some(family) = pattern.strip_suffix(".*") {
        return prepared.event_type.split('.').next() == Some(family);
    }
    prepared.names().contains(&pattern)
}

/// Whether the filter sends `prepared`, judged at `severity` (a clear's
/// raise's), from a node of `service_kind`.
pub fn passes(
    filter: &SnmpFilter,
    prepared: &Prepared,
    severity: Severity,
    service_kind: &str,
) -> bool {
    if filter.exclude.iter().any(|p| names(p, prepared)) {
        return false;
    }
    // What happens at a site reaches a cloud destination only when it asks
    // (`docs/SNMP.md` §2.8); the site's own NOC hears it from the site.
    if !filter.sites && !prepared.about.site_id.is_empty() {
        return false;
    }
    if !filter.tenants.is_empty() {
        if let Some(tenant) = &prepared.tenant_id {
            if !filter.tenants.iter().any(|t| t.to_string() == *tenant) {
                return false;
            }
        }
    }
    if !filter.service_kinds.is_empty() && !filter.service_kinds.iter().any(|k| k == service_kind) {
        return false;
    }
    let included = filter.include.iter().any(|p| names(p, prepared));
    if !included && prepared.trap.is_none() && !catalog::sent_by_default(&prepared.event_type) {
        return false;
    }
    match filter.min_severity.as_deref() {
        Some(min) => rank(severity) >= rank_named(min),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::prepare;
    use serde_json::json;

    fn trunk_down() -> Prepared {
        prepare(
            "trunk.health_changed",
            &json!({"trunk_id":"t","status":"down","node_id":"sbc-1"}),
        )
        .unwrap()
    }

    fn call_ended(tenant: &str) -> Prepared {
        prepare("call.ended", &json!({"tenant_id": tenant})).unwrap()
    }

    #[test]
    fn the_default_sends_alarms_and_leaves_out_the_busy_families() {
        let f = SnmpFilter::default();
        assert!(passes(&f, &trunk_down(), Severity::Major, "sbc"));
        assert!(!passes(
            &f,
            &call_ended("t"),
            Severity::Indeterminate,
            "call-manager"
        ));
        let user = prepare("user.created", &json!({})).unwrap();
        assert!(passes(&f, &user, Severity::Indeterminate, "admin"));
    }

    #[test]
    fn a_sites_traps_reach_a_cloud_destination_that_asks_for_them() {
        let mut at_site = trunk_down();
        at_site.about.site_id = "site-7".into();
        let f = SnmpFilter::default();
        assert!(!passes(&f, &at_site, Severity::Major, "sbc"));
        assert!(passes(&f, &trunk_down(), Severity::Major, "sbc"));
        let f = SnmpFilter {
            sites: true,
            ..Default::default()
        };
        assert!(passes(&f, &at_site, Severity::Major, "sbc"));
    }

    #[test]
    fn include_and_exclude_by_type_family_and_trap() {
        let mut f = SnmpFilter {
            include: vec!["call.*".into()],
            ..Default::default()
        };
        assert!(passes(&f, &call_ended("t"), Severity::Indeterminate, ""));
        f.include = vec!["call.ended".into()];
        assert!(passes(&f, &call_ended("t"), Severity::Indeterminate, ""));
        f.exclude = vec!["fcpEventNotification".into()];
        assert!(!passes(&f, &call_ended("t"), Severity::Indeterminate, ""));
        f.exclude = vec!["fcpTrunkDown".into()];
        assert!(!passes(&f, &trunk_down(), Severity::Major, ""));
        f.exclude = vec!["trunk.*".into()];
        assert!(!passes(&f, &trunk_down(), Severity::Major, ""));
    }

    #[test]
    fn severity_tenants_and_kinds() {
        let tenant = fcp_core::TenantId::new();
        let f = SnmpFilter {
            min_severity: Some("major".into()),
            ..Default::default()
        };
        assert!(passes(&f, &trunk_down(), Severity::Major, ""));
        assert!(!passes(&f, &trunk_down(), Severity::Minor, ""));
        let f = SnmpFilter {
            tenants: vec![tenant],
            include: vec!["call.*".into()],
            ..Default::default()
        };
        assert!(passes(
            &f,
            &call_ended(&tenant.to_string()),
            Severity::Indeterminate,
            ""
        ));
        assert!(!passes(
            &f,
            &call_ended("tenant-other"),
            Severity::Indeterminate,
            ""
        ));
        // The platform's own concerns no tenant and is sent.
        assert!(passes(&f, &trunk_down(), Severity::Major, ""));
        let f = SnmpFilter {
            service_kinds: vec!["sbc".into()],
            ..Default::default()
        };
        assert!(passes(&f, &trunk_down(), Severity::Major, "sbc"));
        assert!(!passes(&f, &trunk_down(), Severity::Major, "call-manager"));
    }
}
