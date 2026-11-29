//! Dial plans (`docs/LOCATION_DIAL_PLANS.md`): a tenant's numbering and
//! operator, and each location's extension length, operator on 0, site code
//! and outside-line prefix.

use crate::calling::CallTarget;
use serde::{Deserialize, Serialize};

/// How a tenant's extensions are numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum Numbering {
    /// Unique across the tenant; any extension dialed alone (today's).
    #[default]
    Tenant,
    /// Unique within a location; another reached by its site code (L2).
    Location,
}

/// The tenant's dial plan.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TenantDialPlan {
    #[serde(default)]
    pub numbering: Numbering,
    /// The digit that starts "another site" in `location` numbering.
    #[serde(default)]
    pub site_prefix: Option<String>,
    /// 0 for a caller with no location, or at a location without one.
    #[serde(default)]
    pub operator: Option<CallTarget>,
    /// The length of a new extension where its location sets none.
    #[serde(default)]
    pub default_extension_length: Option<u8>,
}

/// Whose stack serves a location's phones (`docs/LOCATION_DIAL_PLANS.md`
/// L4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServedBy {
    Cloud,
    Site(crate::SiteId),
}

/// A location's dial plan.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LocationDialPlan {
    /// The length of the location's extensions, 2 to 6.
    #[serde(default)]
    pub extension_length: Option<u8>,
    /// 0 for the location's callers.
    #[serde(default)]
    pub operator: Option<CallTarget>,
    /// Digits unique in the tenant, reaching the location from another
    /// (L2).
    #[serde(default)]
    pub site_code: Option<String>,
    /// Stripped before an outside call is routed, e.g. 9.
    #[serde(default)]
    pub outside_prefix: Option<String>,
    /// Whose stack serves the location's phones (L4): the cloud's or a
    /// hybrid site's, and an extension here is rung there — a site sends
    /// the call up its link, the cloud's SBC down the serving site's.
    /// Unset, wherever the call is, as before L4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub served_by: Option<ServedBy>,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

impl TenantDialPlan {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(p) = &self.site_prefix {
            if !digits(p) || p.len() > 2 || p.starts_with('0') {
                return Err("site_prefix is one or two digits, not starting with 0".into());
            }
        }
        if self.numbering == Numbering::Location && self.site_prefix.is_none() {
            return Err(
                "numbering by location needs a site_prefix: the digit that starts another location's site code".into(),
            );
        }
        if let Some(n) = self.default_extension_length {
            if !(2..=6).contains(&n) {
                return Err("default_extension_length is 2 to 6".into());
            }
        }
        Ok(())
    }
}

impl LocationDialPlan {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(n) = self.extension_length {
            if !(2..=6).contains(&n) {
                return Err("extension_length is 2 to 6".into());
            }
        }
        if let Some(c) = &self.site_code {
            if !digits(c) || c.len() > 4 {
                return Err("site_code is one to four digits".into());
            }
        }
        if let Some(p) = &self.outside_prefix {
            if !digits(p) || p.len() > 2 || p.starts_with('0') {
                return Err("outside_prefix is one or two digits, not starting with 0".into());
            }
        }
        Ok(())
    }

    /// The number dialed past the outside prefix, if it starts with it and
    /// something follows.
    pub fn outside_number<'a>(&self, dialed: &'a str) -> Option<&'a str> {
        let prefix = self.outside_prefix.as_deref()?;
        dialed
            .strip_prefix(prefix)
            .filter(|rest| digits(rest) || rest.starts_with('+'))
    }
}

/// What a dialed string reaches by the dial plan alone, before the rest of
/// the call path (`docs/LOCATION_DIAL_PLANS.md` §2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reaches", rename_all = "snake_case")]
pub enum DialPlanStep {
    /// 0: the location's operator, else the tenant's.
    Operator {
        target: CallTarget,
        from: OperatorFrom,
    },
    /// The outside prefix stripped: what follows goes out.
    Outside { number: String },
    /// The dial plan says nothing: the call path decides, as before.
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatorFrom {
    Location,
    Tenant,
}

/// What `dialed` reaches for a caller at a location with `location`'s plan
/// (none for a caller placed nowhere), under the tenant's `tenant` plan.
pub fn resolve(
    dialed: &str,
    tenant: &TenantDialPlan,
    location: Option<&LocationDialPlan>,
) -> DialPlanStep {
    if dialed == "0" {
        if let Some(target) = location.and_then(|l| l.operator.clone()) {
            return DialPlanStep::Operator {
                target,
                from: OperatorFrom::Location,
            };
        }
        if let Some(target) = tenant.operator.clone() {
            return DialPlanStep::Operator {
                target,
                from: OperatorFrom::Tenant,
            };
        }
        return DialPlanStep::Unchanged;
    }
    if let Some(number) = location.and_then(|l| l.outside_number(dialed)) {
        return DialPlanStep::Outside {
            number: number.to_string(),
        };
    }
    DialPlanStep::Unchanged
}

/// In `location` numbering, the location a site prefix and site code name
/// and the extension after them (`8` `23` `101` → (HQ, `101`)). Site codes
/// are prefix-free, so at most one matches.
pub fn by_site_code<'a>(
    dialed: &'a str,
    tenant: &TenantDialPlan,
    locations: &[(crate::LocationId, LocationDialPlan)],
) -> Option<(crate::LocationId, &'a str)> {
    if tenant.numbering != Numbering::Location {
        return None;
    }
    let rest = dialed.strip_prefix(tenant.site_prefix.as_deref()?)?;
    locations.iter().find_map(|(id, plan)| {
        let ext = rest.strip_prefix(plan.site_code.as_deref()?)?;
        digits(ext).then_some((*id, ext))
    })
}

/// How an extension is dialed from `from`: its number, or — numbering by
/// location, from anywhere but its own location — the site prefix, its
/// location's site code and its number. `None` when it cannot be dialed
/// from there (its location has no site code).
pub fn dial_string(
    plan: &TenantDialPlan,
    plans: &[(crate::LocationId, LocationDialPlan)],
    from: Option<&crate::LocationId>,
    number: &str,
    at: Option<&crate::LocationId>,
) -> Option<String> {
    if plan.numbering != Numbering::Location {
        return Some(number.to_string());
    }
    match at {
        None => Some(number.to_string()),
        Some(at) if Some(at) == from => Some(number.to_string()),
        Some(at) => {
            let code = plans
                .iter()
                .find(|(id, _)| id == at)
                .and_then(|(_, p)| p.site_code.as_deref())?;
            Some(format!(
                "{}{code}{number}",
                plan.site_prefix.as_deref().unwrap_or_default()
            ))
        }
    }
}

/// Where dial plans are kept.
#[async_trait::async_trait]
pub trait DialPlanStore: Send + Sync {
    async fn get_tenant_dial_plan(
        &self,
        tenant: &crate::TenantId,
    ) -> anyhow::Result<TenantDialPlan>;
    async fn put_tenant_dial_plan(
        &self,
        tenant: &crate::TenantId,
        plan: &TenantDialPlan,
    ) -> anyhow::Result<()>;
    /// Every location's plan in the tenant, by location id.
    async fn list_location_dial_plans(
        &self,
        tenant: &crate::TenantId,
    ) -> anyhow::Result<Vec<(crate::LocationId, LocationDialPlan)>>;
    async fn get_location_dial_plan(
        &self,
        tenant: &crate::TenantId,
        location: &crate::LocationId,
    ) -> anyhow::Result<LocationDialPlan>;
    async fn put_location_dial_plan(
        &self,
        tenant: &crate::TenantId,
        location: &crate::LocationId,
        plan: &LocationDialPlan,
    ) -> anyhow::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_reaches_the_locations_operator_else_the_tenants() {
        let tenant = TenantDialPlan {
            operator: Some(CallTarget::Queue("reception".into())),
            ..Default::default()
        };
        let hq = LocationDialPlan {
            operator: Some(CallTarget::Extension("100".into())),
            outside_prefix: Some("9".into()),
            ..Default::default()
        };
        let branch = LocationDialPlan::default();
        assert_eq!(
            resolve("0", &tenant, Some(&hq)),
            DialPlanStep::Operator {
                target: CallTarget::Extension("100".into()),
                from: OperatorFrom::Location
            }
        );
        assert_eq!(
            resolve("0", &tenant, Some(&branch)),
            DialPlanStep::Operator {
                target: CallTarget::Queue("reception".into()),
                from: OperatorFrom::Tenant
            }
        );
        assert_eq!(
            resolve("0", &TenantDialPlan::default(), None),
            DialPlanStep::Unchanged
        );
        // The outside prefix at its location only.
        assert_eq!(
            resolve("915125550100", &tenant, Some(&hq)),
            DialPlanStep::Outside {
                number: "15125550100".into()
            }
        );
        assert_eq!(
            resolve("915125550100", &tenant, Some(&branch)),
            DialPlanStep::Unchanged
        );
        assert_eq!(resolve("9", &tenant, Some(&hq)), DialPlanStep::Unchanged);
        assert_eq!(resolve("101", &tenant, Some(&hq)), DialPlanStep::Unchanged);
    }

    #[test]
    fn a_number_is_dialed_with_its_site_code_from_elsewhere() {
        let plan = TenantDialPlan {
            numbering: Numbering::Location,
            site_prefix: Some("8".into()),
            ..Default::default()
        };
        let (hq, branch) = (crate::LocationId::new(), crate::LocationId::new());
        let plans = vec![
            (
                hq,
                LocationDialPlan {
                    site_code: Some("23".into()),
                    ..Default::default()
                },
            ),
            (branch, LocationDialPlan::default()),
        ];
        assert_eq!(
            dial_string(&plan, &plans, Some(&hq), "101", Some(&hq)).as_deref(),
            Some("101")
        );
        assert_eq!(
            dial_string(&plan, &plans, Some(&branch), "101", Some(&hq)).as_deref(),
            Some("823101")
        );
        assert_eq!(
            dial_string(&plan, &plans, None, "101", Some(&hq)).as_deref(),
            Some("823101")
        );
        assert_eq!(
            dial_string(&plan, &plans, Some(&branch), "500", None).as_deref(),
            Some("500")
        );
        assert_eq!(
            dial_string(&plan, &plans, Some(&hq), "7", Some(&branch)),
            None
        );
        let unique = TenantDialPlan::default();
        assert_eq!(
            dial_string(&unique, &plans, Some(&branch), "101", Some(&hq)).as_deref(),
            Some("101")
        );
    }

    #[test]
    fn a_site_code_names_its_location() {
        let tenant = TenantDialPlan {
            numbering: Numbering::Location,
            site_prefix: Some("8".into()),
            ..Default::default()
        };
        let (a, b) = (crate::LocationId::new(), crate::LocationId::new());
        let plans = vec![
            (
                a,
                LocationDialPlan {
                    site_code: Some("23".into()),
                    ..Default::default()
                },
            ),
            (
                b,
                LocationDialPlan {
                    site_code: Some("4".into()),
                    ..Default::default()
                },
            ),
        ];
        assert_eq!(by_site_code("823101", &tenant, &plans), Some((a, "101")));
        assert_eq!(by_site_code("841001", &tenant, &plans), Some((b, "1001")));
        assert_eq!(by_site_code("823", &tenant, &plans), None);
        assert_eq!(by_site_code("101", &tenant, &plans), None);
        let unique = TenantDialPlan {
            numbering: Numbering::Tenant,
            ..tenant
        };
        assert_eq!(by_site_code("823101", &unique, &plans), None);
    }

    #[test]
    fn plans_are_checked() {
        assert!(LocationDialPlan {
            extension_length: Some(7),
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(LocationDialPlan {
            outside_prefix: Some("0".into()),
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(TenantDialPlan {
            numbering: Numbering::Location,
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(TenantDialPlan {
            numbering: Numbering::Location,
            site_prefix: Some("8".into()),
            ..Default::default()
        }
        .validate()
        .is_ok());
        assert!(TenantDialPlan::default().validate().is_ok());
    }
}
