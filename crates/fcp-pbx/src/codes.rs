//! Client matter codes (CMC) and forced authorization codes (FAC) as a
//! node's file held them, and as the tables keep them
//! ([`fcp_core::account_codes`]): a node's `[pbx.cmc]` and `[pbx.fac]` move
//! to the tables at its first start (`docs/CONFIGURATION_IN_DATABASE.md`
//! C9c2). Held in the file they were never asked for; a call manager asks
//! for the tables' on the calls they name.

use crate::config::{CmcConfig, FacConfig};
use fcp_core::account_codes::{
    AuthorizationCode, ClientMatterCode, CodeRule, DEFAULT_CMC_DIGITS, DEFAULT_FAC_DIGITS,
};
use fcp_core::TenantId;

fn rule(enabled: bool, required_for: &[String], digits: u32, default: u32) -> CodeRule {
    CodeRule {
        enabled,
        required_for: required_for
            .iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        digits: if digits == 0 { default } else { digits },
    }
}

impl CmcConfig {
    /// The rule and the codes this file's `[pbx.cmc]` stands for, in
    /// `tenant`.
    pub fn to_records(&self, tenant: TenantId) -> (CodeRule, Vec<ClientMatterCode>) {
        (
            rule(
                self.enabled,
                &self.required_for,
                self.digits,
                DEFAULT_CMC_DIGITS,
            ),
            self.valid_codes
                .iter()
                .map(|c| ClientMatterCode::new(tenant, c.trim()))
                .collect(),
        )
    }
}

impl FacConfig {
    /// The rule and the codes this file's `[pbx.fac]` stands for, in
    /// `tenant`: each code named by its place in the file (`fac-1`, …), as
    /// the file gave them no names.
    pub fn to_records(&self, tenant: TenantId) -> (CodeRule, Vec<AuthorizationCode>) {
        (
            rule(
                self.enabled,
                &self.required_for,
                self.digits,
                DEFAULT_FAC_DIGITS,
            ),
            self.valid_codes
                .iter()
                .enumerate()
                .map(|(i, c)| AuthorizationCode::new(tenant, &format!("fac-{}", i + 1), c.trim()))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_codes_become_records() {
        let t = TenantId::new();
        let fac = FacConfig {
            enabled: true,
            required_for: vec!["011*".into(), " ".into()],
            valid_codes: vec!["1234".into(), "5678".into()],
            digits: 4,
        };
        let (rule, codes) = fac.to_records(t);
        assert!(rule.enabled);
        assert_eq!(rule.required_for, ["011*"]);
        assert_eq!(rule.digits, 4);
        assert_eq!(
            codes
                .iter()
                .map(|c| (c.name.as_str(), c.code.as_str(), c.tenant_id))
                .collect::<Vec<_>>(),
            [("fac-1", "1234", t), ("fac-2", "5678", t)]
        );
        let cmc = CmcConfig::default();
        let (rule, codes) = cmc.to_records(t);
        assert!(!rule.enabled);
        assert_eq!(rule.digits, DEFAULT_CMC_DIGITS);
        assert!(codes.is_empty());
    }
}
