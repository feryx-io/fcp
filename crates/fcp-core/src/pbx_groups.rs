//! A tenant's hunt groups and pickup groups
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9c), which a call manager's
//! `[pbx.hunt_groups]` and `[pbx.pickup_groups]` held until they moved here.
//!
//! A hunt group is a number in the tenant's dial plan that rings its
//! members; a pickup group is a set of extensions that may pick up each
//! other's ringing calls (`*8`).

use crate::TenantId;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// How a hunt group rings its members.
pub const HUNT_STRATEGIES: &[&str] = &["simultaneous", "sequential", "round_robin", "random"];

/// The most members a group holds.
pub const MAX_MEMBERS: usize = 200;

/// A tenant's hunt group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HuntGroupRecord {
    /// `hunt-<uuid>`.
    pub id: String,
    pub tenant_id: TenantId,
    /// The number callers dial: unique in the tenant's dial plan.
    pub extension: String,
    pub name: String,
    /// One of [`HUNT_STRATEGIES`].
    pub strategy: String,
    /// Member extensions, in ringing order.
    pub members: Vec<String>,
    /// Seconds each member rings (sequential and round robin).
    pub ring_timeout_secs: u32,
    /// Seconds before the group gives up.
    pub total_timeout_secs: u32,
    /// Where a call nobody answers goes (`voicemail:5000`, an extension).
    pub no_answer_destination: Option<String>,
    /// Skip members known to be busy.
    pub skip_busy: bool,
    pub enabled: bool,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl HuntGroupRecord {
    /// A new, enabled group ringing everyone at once, with the file's
    /// timeouts (20 s a member, 30 s in all).
    pub fn new(tenant_id: TenantId, extension: &str, name: &str) -> Self {
        let now = SystemTime::now();
        Self {
            id: format!("hunt-{}", uuid::Uuid::new_v4()),
            tenant_id,
            extension: extension.to_string(),
            name: name.to_string(),
            strategy: "simultaneous".to_string(),
            members: Vec::new(),
            ring_timeout_secs: 20,
            total_timeout_secs: 30,
            no_answer_destination: None,
            skip_busy: false,
            enabled: true,
            created_at: now,
            updated_at: now,
        }
    }

    /// Refuse a group no phone could dial or that rings nobody.
    pub fn validate(&self) -> Result<(), String> {
        if !is_extension(&self.extension) {
            return Err(format!(
                "extension must be 1 to 16 digits, `*` or `#`, got {:?}",
                self.extension
            ));
        }
        if self.name.trim().is_empty() || self.name.len() > 64 {
            return Err("name must be 1 to 64 characters".into());
        }
        if !HUNT_STRATEGIES.contains(&self.strategy.as_str()) {
            return Err(format!(
                "strategy must be one of {}, got {:?}",
                HUNT_STRATEGIES.join(", "),
                self.strategy
            ));
        }
        check_members(&self.members)?;
        if self.members.iter().any(|m| m == &self.extension) {
            return Err("a hunt group cannot ring its own number".into());
        }
        if self.ring_timeout_secs == 0 || self.ring_timeout_secs > 600 {
            return Err("ring_timeout_secs must be 1 to 600".into());
        }
        if self.total_timeout_secs == 0 || self.total_timeout_secs > 3600 {
            return Err("total_timeout_secs must be 1 to 3600".into());
        }
        if self
            .no_answer_destination
            .as_deref()
            .is_some_and(|d| d.trim().is_empty())
        {
            return Err("no_answer_destination must not be blank".into());
        }
        Ok(())
    }
}

/// A tenant's pickup group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PickupGroupRecord {
    /// `pickup-<uuid>`.
    pub id: String,
    pub tenant_id: TenantId,
    /// Unique in the tenant.
    pub name: String,
    /// Member extensions; an extension is in at most one of the tenant's
    /// groups.
    pub members: Vec<String>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl PickupGroupRecord {
    pub fn new(tenant_id: TenantId, name: &str) -> Self {
        let now = SystemTime::now();
        Self {
            id: format!("pickup-{}", uuid::Uuid::new_v4()),
            tenant_id,
            name: name.to_string(),
            members: Vec::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.len() > 64 {
            return Err("name must be 1 to 64 characters".into());
        }
        check_members(&self.members)
    }
}

/// The first extension two of a tenant's pickup groups share, and the
/// other group's name.
pub fn pickup_overlap<'a>(
    group: &PickupGroupRecord,
    others: impl IntoIterator<Item = &'a PickupGroupRecord>,
) -> Option<(String, String)> {
    for other in others {
        if other.id == group.id || other.name.eq_ignore_ascii_case(&group.name) {
            continue;
        }
        if let Some(m) = group.members.iter().find(|m| other.members.contains(m)) {
            return Some((m.clone(), other.name.clone()));
        }
    }
    None
}

fn is_extension(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 16
        && s.bytes()
            .all(|b| b.is_ascii_digit() || b == b'*' || b == b'#')
}

fn check_members(members: &[String]) -> Result<(), String> {
    if members.len() > MAX_MEMBERS {
        return Err(format!("a group holds at most {MAX_MEMBERS} members"));
    }
    let mut seen = std::collections::HashSet::new();
    for m in members {
        if m.trim().is_empty() || m.len() > 64 {
            return Err(format!("member {m:?} must be 1 to 64 characters"));
        }
        if !seen.insert(m.as_str()) {
            return Err(format!("member {m:?} is listed twice"));
        }
    }
    Ok(())
}

/// Where a tenant's hunt and pickup groups are kept.
#[async_trait]
pub trait PbxGroupStore: Send + Sync {
    async fn list_hunt_groups(&self, tenant_id: &TenantId) -> anyhow::Result<Vec<HuntGroupRecord>>;
    async fn get_hunt_group(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<HuntGroupRecord>>;
    /// Written whole, by id.
    async fn put_hunt_group(&self, group: &HuntGroupRecord) -> anyhow::Result<()>;
    async fn delete_hunt_group(&self, tenant_id: &TenantId, id: &str) -> anyhow::Result<bool>;

    async fn list_pickup_groups(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<PickupGroupRecord>>;
    async fn get_pickup_group(
        &self,
        tenant_id: &TenantId,
        id: &str,
    ) -> anyhow::Result<Option<PickupGroupRecord>>;
    async fn put_pickup_group(&self, group: &PickupGroupRecord) -> anyhow::Result<()>;
    async fn delete_pickup_group(&self, tenant_id: &TenantId, id: &str) -> anyhow::Result<bool>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hunt_group_is_checked() {
        let mut g = HuntGroupRecord::new(TenantId::nil(), "5000", "Sales");
        g.members = vec!["1001".into(), "1002".into()];
        assert!(g.validate().is_ok());
        for bad in [
            {
                let mut b = g.clone();
                b.extension = "50a".into();
                b
            },
            {
                let mut b = g.clone();
                b.strategy = "ring_all".into();
                b
            },
            {
                let mut b = g.clone();
                b.members.push("1001".into());
                b
            },
            {
                let mut b = g.clone();
                b.members.push("5000".into());
                b
            },
            {
                let mut b = g.clone();
                b.ring_timeout_secs = 0;
                b
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn pickup_groups_share_no_member() {
        let mut a = PickupGroupRecord::new(TenantId::nil(), "floor1");
        a.members = vec!["1001".into(), "1002".into()];
        let mut b = PickupGroupRecord::new(TenantId::nil(), "floor2");
        b.members = vec!["1003".into()];
        assert_eq!(pickup_overlap(&a, [&b]), None);
        b.members.push("1002".into());
        assert_eq!(
            pickup_overlap(&a, [&b]),
            Some(("1002".to_string(), "floor2".to_string()))
        );
    }
}
