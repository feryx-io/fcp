//! Hunt and pickup groups as the tables keep them
//! ([`fcp_core::pbx_groups`]) and as a node runs them, both ways: a node's
//! `[pbx.hunt_groups]` and `[pbx.pickup_groups]` move to the tables at its
//! first start (`docs/CONFIGURATION_IN_DATABASE.md` C9c), and a stored group
//! runs as the file's did.

use crate::config::{HuntGroupConfig, PickupGroupConfig, RingStrategy};
use fcp_core::pbx_groups::{HuntGroupRecord, PickupGroupRecord};
use fcp_core::TenantId;

/// A strategy as the table writes it.
pub fn strategy_name(strategy: RingStrategy) -> &'static str {
    match strategy {
        RingStrategy::Simultaneous => "simultaneous",
        RingStrategy::Sequential => "sequential",
        RingStrategy::RoundRobin => "round_robin",
        RingStrategy::Random => "random",
    }
}

/// A strategy the table names; any other rings everyone at once.
pub fn parse_strategy(strategy: &str) -> RingStrategy {
    match strategy {
        "sequential" => RingStrategy::Sequential,
        "round_robin" => RingStrategy::RoundRobin,
        "random" => RingStrategy::Random,
        _ => RingStrategy::Simultaneous,
    }
}

impl HuntGroupConfig {
    /// The group a stored record runs as, in the record's tenant.
    pub fn from_record(record: &HuntGroupRecord) -> Self {
        HuntGroupConfig {
            name: record.name.clone(),
            tenant: Some(record.tenant_id),
            strategy: parse_strategy(&record.strategy),
            members: record.members.clone(),
            ring_timeout: record.ring_timeout_secs,
            total_timeout: record.total_timeout_secs,
            no_answer_destination: record.no_answer_destination.clone(),
            skip_busy: record.skip_busy,
        }
    }

    /// The tenant this file group serves: its own `tenant`, else the node's
    /// default.
    pub fn tenant_or(&self, default_tenant: TenantId) -> TenantId {
        self.tenant.unwrap_or(default_tenant)
    }

    /// This group, kept in the file under `extension`, as a record.
    pub fn to_record(&self, extension: &str, default_tenant: TenantId) -> HuntGroupRecord {
        let name = if self.name.trim().is_empty() {
            extension.to_string()
        } else {
            self.name.clone()
        };
        let mut r = HuntGroupRecord::new(self.tenant_or(default_tenant), extension, &name);
        r.strategy = strategy_name(self.strategy).to_string();
        r.members = self.members.clone();
        r.ring_timeout_secs = self.ring_timeout;
        r.total_timeout_secs = self.total_timeout;
        r.no_answer_destination = self.no_answer_destination.clone();
        r.skip_busy = self.skip_busy;
        r
    }
}

impl PickupGroupConfig {
    pub fn from_record(record: &PickupGroupRecord) -> Self {
        PickupGroupConfig {
            members: record.members.clone(),
        }
    }

    /// This group, kept in the file under `name`, as a record of `tenant`.
    pub fn to_record(&self, name: &str, tenant: TenantId) -> PickupGroupRecord {
        let mut r = PickupGroupRecord::new(tenant, name);
        r.members = self.members.clone();
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_groups_moved_and_read_back_run_as_they_did() {
        let file: crate::PbxConfig = toml::from_str(
            r#"
[hunt_groups.5000]
name = "Sales"
strategy = "round_robin"
members = ["1001", "1002"]
ring_timeout = 15
total_timeout = 45
no_answer_destination = "voicemail:5000"
skip_busy = true

[pickup_groups.floor1]
members = ["1001", "1003"]
"#,
        )
        .unwrap();
        let tenant = TenantId::new();
        let hunt = &file.hunt_groups["5000"];
        let record = hunt.to_record("5000", tenant);
        assert_eq!(record.tenant_id, tenant);
        assert!(record.validate().is_ok(), "{:?}", record.validate());
        let mut back = HuntGroupConfig::from_record(&record);
        assert_eq!(back.tenant, Some(tenant));
        back.tenant = None;
        assert_eq!(&back, hunt);

        let pickup = &file.pickup_groups["floor1"];
        let record = pickup.to_record("floor1", tenant);
        assert_eq!(&PickupGroupConfig::from_record(&record), pickup);
    }
}
