//! Phone models: the catalog of phones a device can be
//! (`docs/PHONE_MODELS.md`).
//!
//! The platform's models are offered to every tenant. A tenant adds its
//! own, and overrides a platform model by a row of its own that names it
//! (`overrides`), to give it another template or hide it. Deleting the
//! override restores the platform's. [`catalog_for`] builds what one
//! tenant sees, and the API, the device form and provisioning all read it.

use std::time::SystemTime;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::config_template::{fold_model, ConfigTemplate, PhoneVendor};
use crate::identifiers::TenantId;

/// The most names (a model's name and its aliases) one model has.
pub const MAX_ALIASES: usize = 20;

/// One row of `phone_models` (§3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneModel {
    /// `pm-<uuid>`.
    pub id: String,
    /// Unset for the platform's; else the tenant's own.
    pub tenant_id: Option<TenantId>,
    pub vendor: PhoneVendor,
    /// What people pick and what is shown: `VVX 250`, `T54W`.
    pub name: String,
    /// Other spellings that name it, such as the User-Agent's `VVX_250` or
    /// the marketing `Poly VVX 250`. Matching folds case, spaces, `-` and
    /// `_` as [`crate::config_template::model_matches`] does.
    pub aliases: Vec<String>,
    /// Line keys on the phone: the most lines a device of it is given.
    pub line_keys: u8,
    pub blf: bool,
    pub video: bool,
    /// It takes an expansion module.
    pub sidecar: bool,
    /// The template a device of this model gets when it names none. Unset
    /// is "pick by vendor and pattern".
    pub template_id: Option<String>,
    /// On a tenant's row only: the platform model it stands in for.
    pub overrides: Option<String>,
    /// On a tenant's override only: the platform model is not offered to
    /// this tenant.
    pub hidden: bool,
    /// Still matched, not offered for new devices.
    pub discontinued: bool,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl PhoneModel {
    /// A new model with a fresh id, one line key and nothing else.
    pub fn new(tenant_id: Option<TenantId>, vendor: PhoneVendor, name: &str) -> Self {
        let now = SystemTime::now();
        Self {
            id: new_id(),
            tenant_id,
            vendor,
            name: name.trim().to_string(),
            aliases: Vec::new(),
            line_keys: 1,
            blf: false,
            video: false,
            sidecar: false,
            template_id: None,
            overrides: None,
            hidden: false,
            discontinued: false,
            created_at: now,
            updated_at: now,
        }
    }

    /// A tenant's override of `platform`, with nothing changed yet.
    pub fn override_of(tenant_id: TenantId, platform: &PhoneModel) -> Self {
        let mut row = Self::new(Some(tenant_id), platform.vendor, &platform.name);
        row.overrides = Some(platform.id.clone());
        row.line_keys = platform.line_keys;
        row
    }

    /// Whether this row stands in for a platform model.
    pub fn is_override(&self) -> bool {
        self.overrides.is_some()
    }

    /// Its name, then its aliases.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }

    /// Whether `text` names this model: its name or an alias, folded.
    pub fn is_named(&self, text: &str) -> bool {
        let text = fold_model(text);
        !text.is_empty() && self.names().any(|n| fold_model(n) == text)
    }

    /// Trims the name and aliases, drops empty and repeated aliases (and
    /// one that is the name), and checks what is left.
    pub fn normalize(&mut self) -> Result<(), String> {
        self.name = self.name.trim().to_string();
        if self.is_override() {
            return Ok(());
        }
        if self.name.is_empty() {
            return Err("a phone model needs a name".to_string());
        }
        if self.name.chars().count() > 64 {
            return Err("a phone model's name is at most 64 characters".to_string());
        }
        if fold_model(&self.name).is_empty() {
            return Err(format!(
                "`{}` is not a model's name: give letters or digits",
                self.name
            ));
        }
        if self.vendor == PhoneVendor::Generic {
            return Err("a phone model's vendor is a phone's vendor, not `generic`".to_string());
        }
        let mut seen = vec![fold_model(&self.name)];
        let mut aliases = Vec::new();
        for alias in &self.aliases {
            let alias = alias.trim();
            let folded = fold_model(alias);
            if folded.is_empty() || seen.contains(&folded) {
                continue;
            }
            if alias.chars().count() > 64 {
                return Err(format!("alias `{alias}` is longer than 64 characters"));
            }
            seen.push(folded);
            aliases.push(alias.to_string());
        }
        if aliases.len() > MAX_ALIASES {
            return Err(format!("a phone model has at most {MAX_ALIASES} aliases"));
        }
        self.aliases = aliases;
        if self.line_keys == 0 {
            return Err("a phone model has at least one line key".to_string());
        }
        if self.hidden {
            return Err("only a tenant's override of a platform model is hidden".to_string());
        }
        Ok(())
    }

    /// The first of this model's names that another model already has,
    /// within one vendor: two models may not answer to one spelling, or a
    /// phone's report would name both.
    pub fn clash_with<'a>(&self, other: &'a PhoneModel) -> Option<&'a str> {
        if other.id == self.id
            || other.vendor != self.vendor
            || other.is_override()
            || self.is_override()
        {
            return None;
        }
        let mine: Vec<String> = self.names().map(fold_model).collect();
        other.names().find(|n| mine.contains(&fold_model(n)))
    }
}

/// A fresh `pm-<uuid>`.
pub fn new_id() -> String {
    format!("pm-{}", uuid::Uuid::new_v4())
}

/// One model as a tenant sees it (§3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogEntry {
    /// The model with the tenant's override laid on: its template and
    /// whether it is hidden.
    pub model: PhoneModel,
    /// The platform's model, not the tenant's own.
    pub platform: bool,
    /// The tenant's override of it, when it has one.
    pub override_id: Option<String>,
}

impl CatalogEntry {
    /// Whether the tenant is offered it for a new device.
    pub fn offered(&self) -> bool {
        !self.model.hidden && !self.model.discontinued
    }
}

/// What one tenant sees: the platform's models with its overrides laid on
/// (hidden ones kept, marked, so a device that names one still finds it),
/// then its own, by vendor and name.
pub fn catalog_for(platform: &[PhoneModel], tenant: &[PhoneModel]) -> Vec<CatalogEntry> {
    let mut entries: Vec<CatalogEntry> = platform
        .iter()
        .filter(|m| m.tenant_id.is_none())
        .map(|m| {
            let over = tenant
                .iter()
                .find(|o| o.overrides.as_deref() == Some(m.id.as_str()));
            let mut model = m.clone();
            if let Some(o) = over {
                if o.template_id.is_some() {
                    model.template_id = o.template_id.clone();
                }
                model.hidden = o.hidden;
            }
            CatalogEntry {
                model,
                platform: true,
                override_id: over.map(|o| o.id.clone()),
            }
        })
        .collect();
    entries.extend(
        tenant
            .iter()
            .filter(|m| m.tenant_id.is_some() && !m.is_override())
            .map(|m| CatalogEntry {
                model: m.clone(),
                platform: false,
                override_id: None,
            }),
    );
    entries.sort_by(|a, b| {
        (a.model.vendor.to_string(), fold_model(&a.model.name))
            .cmp(&(b.model.vendor.to_string(), fold_model(&b.model.name)))
    });
    entries
}

/// The entry `text` names, for a phone of `vendor`: by name or alias,
/// folded. Without a vendor, only a spelling one vendor's model alone
/// answers to. The tenant's own model wins a tie with the platform's.
pub fn find_in_catalog<'a>(
    catalog: &'a [CatalogEntry],
    vendor: Option<PhoneVendor>,
    text: &str,
) -> Option<&'a CatalogEntry> {
    let mut hits: Vec<&CatalogEntry> = catalog
        .iter()
        .filter(|e| vendor.is_none_or(|v| e.model.vendor == v) && e.model.is_named(text))
        .collect();
    hits.sort_by_key(|e| e.platform);
    match vendor {
        Some(_) => hits.first().copied(),
        None => {
            let first = hits.first()?;
            hits.iter()
                .all(|e| e.model.vendor == first.model.vendor)
                .then_some(*first)
        }
    }
}

/// How a device came by its template (§3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum TemplateSource {
    /// The device names it.
    Device,
    /// Its phone model names it.
    Model,
    /// Picked by vendor and pattern.
    Automatic,
}

/// The template a device gets, and how (§3.3): the one it names, else its
/// phone model's, else one picked by vendor and pattern against the
/// model's name and aliases (or, with no model, the text it has). `None`
/// when no template applies, and the phone will get no configuration.
pub fn template_for<'a>(
    templates: &'a [ConfigTemplate],
    named: Option<&str>,
    model: Option<&PhoneModel>,
    vendor: Option<PhoneVendor>,
    model_text: Option<&str>,
) -> Option<(&'a ConfigTemplate, TemplateSource)> {
    if let Some(id) = named {
        return templates
            .iter()
            .find(|t| t.answers_to(id))
            .map(|t| (t, TemplateSource::Device));
    }
    if let Some(t) = model
        .and_then(|m| m.template_id.as_deref())
        .and_then(|id| templates.iter().find(|t| t.answers_to(id)))
    {
        return Some((t, TemplateSource::Model));
    }
    let picked = match model {
        Some(m) => {
            let names: Vec<&str> = m.names().collect();
            crate::config_template::pick_template_by_names(templates, Some(m.vendor), &names)
        }
        None => crate::config_template::pick_template(templates, vendor, model_text),
    };
    picked.map(|t| (t, TemplateSource::Automatic))
}

/// The platform's and tenants' phone models.
#[async_trait]
pub trait PhoneModelStore: Send + Sync {
    /// The platform's models.
    async fn list_platform_phone_models(&self) -> anyhow::Result<Vec<PhoneModel>>;
    /// A tenant's own models and overrides.
    async fn list_tenant_phone_models(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<PhoneModel>>;
    /// Every tenant's own models (not overrides), to check a platform
    /// model's names against.
    async fn list_all_tenant_phone_models(&self) -> anyhow::Result<Vec<PhoneModel>>;
    async fn get_phone_model(&self, id: &str) -> anyhow::Result<Option<PhoneModel>>;
    /// Writes a model; its tenant never changes.
    async fn put_phone_model(&self, model: &PhoneModel) -> anyhow::Result<()>;
    /// Deletes a model, and every tenant's override of it.
    async fn delete_phone_model(&self, id: &str) -> anyhow::Result<bool>;
    /// How many devices name the model.
    async fn count_devices_with_phone_model(&self, id: &str) -> anyhow::Result<u64>;

    /// What `tenant_id` sees (§3.2).
    async fn catalog_for_tenant(&self, tenant_id: &TenantId) -> anyhow::Result<Vec<CatalogEntry>> {
        let platform = self.list_platform_phone_models().await?;
        let tenant = self.list_tenant_phone_models(tenant_id).await?;
        Ok(catalog_for(&platform, &tenant))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(
        tenant: Option<TenantId>,
        vendor: PhoneVendor,
        name: &str,
        aliases: &[&str],
    ) -> PhoneModel {
        let mut m = PhoneModel::new(tenant, vendor, name);
        m.aliases = aliases.iter().map(|a| a.to_string()).collect();
        m
    }

    #[test]
    fn a_model_answers_to_its_name_and_aliases_folded() {
        let m = model(None, PhoneVendor::Polycom, "VVX 250", &["Poly VVX 250"]);
        assert!(m.is_named("VVX_250"));
        assert!(m.is_named("vvx-250"));
        assert!(m.is_named("POLY VVX250"));
        assert!(!m.is_named("VVX 2500"));
        assert!(!m.is_named("  "));
    }

    #[test]
    fn normalize_drops_repeats_and_refuses_what_is_not_a_model() {
        let mut m = model(
            None,
            PhoneVendor::Yealink,
            " T54W ",
            &["t54w", "SIP-T54W", " ", "sip_t54w"],
        );
        m.normalize().unwrap();
        assert_eq!(m.name, "T54W");
        assert_eq!(m.aliases, vec!["SIP-T54W"]);

        let mut m = model(None, PhoneVendor::Yealink, "--", &[]);
        assert!(m.normalize().is_err());
        let mut m = model(None, PhoneVendor::Generic, "X", &[]);
        assert!(m.normalize().is_err());
        let mut m = model(None, PhoneVendor::Yealink, "T54W", &[]);
        m.line_keys = 0;
        assert!(m.normalize().is_err());
        let mut m = model(None, PhoneVendor::Yealink, "T54W", &[]);
        m.hidden = true;
        assert!(m.normalize().is_err());
    }

    #[test]
    fn two_models_of_one_vendor_may_not_share_a_spelling() {
        let a = model(None, PhoneVendor::Polycom, "VVX 250", &["Poly VVX 250"]);
        let b = model(
            None,
            PhoneVendor::Polycom,
            "VVX250 Business",
            &["poly vvx-250"],
        );
        assert_eq!(b.clash_with(&a), Some("Poly VVX 250"));
        let c = model(None, PhoneVendor::Yealink, "VVX 250", &[]);
        assert_eq!(c.clash_with(&a), None);
        assert_eq!(a.clash_with(&a), None);
    }

    #[test]
    fn a_tenant_sees_the_platform_with_its_overrides_and_its_own() {
        let tenant = TenantId::new();
        let vvx = model(None, PhoneVendor::Polycom, "VVX 250", &[]);
        let t54 = model(None, PhoneVendor::Yealink, "T54W", &[]);
        let mut hide = PhoneModel::override_of(tenant, &t54);
        hide.hidden = true;
        let mut retemplate = PhoneModel::override_of(tenant, &vvx);
        retemplate.template_id = Some("tmpl-mine".into());
        let own = model(Some(tenant), PhoneVendor::Snom, "D120", &[]);

        let catalog = catalog_for(
            &[vvx.clone(), t54.clone()],
            &[hide.clone(), retemplate.clone(), own.clone()],
        );
        assert_eq!(catalog.len(), 3);
        let by = |name: &str| catalog.iter().find(|e| e.model.name == name).unwrap();
        assert!(by("VVX 250").platform);
        assert_eq!(
            by("VVX 250").model.template_id.as_deref(),
            Some("tmpl-mine")
        );
        assert_eq!(
            by("VVX 250").override_id.as_deref(),
            Some(retemplate.id.as_str())
        );
        assert!(by("T54W").model.hidden);
        assert!(!by("T54W").offered());
        assert!(!by("D120").platform);
        assert!(by("D120").offered());

        // Another tenant sees the platform's as it is.
        let other = catalog_for(&[vvx, t54], &[]);
        assert!(other
            .iter()
            .all(|e| e.offered() && e.model.template_id.is_none()));
    }

    #[test]
    fn a_spelling_finds_its_model_by_vendor_or_alone() {
        let tenant = TenantId::new();
        let catalog = catalog_for(
            &[
                model(None, PhoneVendor::Polycom, "VVX 250", &["Poly VVX 250"]),
                model(None, PhoneVendor::Yealink, "T54W", &["SIP-T54W"]),
                model(None, PhoneVendor::Snom, "D785", &[]),
            ],
            &[model(Some(tenant), PhoneVendor::Fanvil, "D785", &[])],
        );
        let found = |v, t| find_in_catalog(&catalog, v, t).map(|e| e.model.name.clone());
        assert_eq!(
            found(Some(PhoneVendor::Polycom), "Poly VVX 250").as_deref(),
            Some("VVX 250")
        );
        assert_eq!(found(None, "sip_t54w").as_deref(), Some("T54W"));
        assert_eq!(found(Some(PhoneVendor::Yealink), "VVX 250"), None);
        // Two vendors' D785: only with the vendor.
        assert_eq!(found(None, "D785"), None);
        assert_eq!(
            find_in_catalog(&catalog, Some(PhoneVendor::Fanvil), "D785").map(|e| e.platform),
            Some(false)
        );
    }

    fn template(vendor: PhoneVendor, name: &str, pattern: Option<&str>) -> ConfigTemplate {
        ConfigTemplate {
            id: crate::ConfigTemplateId::new(),
            tenant_id: Some(TenantId::new()),
            overrides: None,
            builtin: None,
            name: name.into(),
            vendor,
            model_pattern: pattern.map(String::from),
            template_body: String::new(),
            description: None,
            created_at: SystemTime::now(),
            updated_at: SystemTime::now(),
        }
    }

    #[test]
    fn a_tenants_copy_stands_in_for_the_platform_template_it_overrides() {
        let mut platform = template(PhoneVendor::Polycom, "Polycom starter", Some("VVX*"));
        platform.tenant_id = None;
        let other = {
            let mut t = template(PhoneVendor::Yealink, "Yealink starter", Some("T*"));
            t.tenant_id = None;
            t
        };
        let mut copy = template(PhoneVendor::Polycom, "Polycom starter", Some("VVX*"));
        copy.overrides = Some(platform.id);
        let pid = platform.id.to_string();

        let templates = crate::config_template::templates_for_tenant(
            vec![platform.clone(), other.clone()],
            vec![copy.clone()],
        );
        assert_eq!(templates.len(), 2, "the platform's is hidden by the copy");
        // A device naming the platform's gets the copy, and so does a pick.
        let (t, _) = template_for(&templates, Some(&pid), None, None, None).unwrap();
        assert_eq!(t.id, copy.id);
        let (t, _) = template_for(
            &templates,
            None,
            None,
            Some(PhoneVendor::Polycom),
            Some("VVX 250"),
        )
        .unwrap();
        assert_eq!(t.id, copy.id);
        // Without the copy, the platform's.
        let templates =
            crate::config_template::templates_for_tenant(vec![platform.clone(), other], vec![]);
        let (t, _) = template_for(&templates, Some(&pid), None, None, None).unwrap();
        assert_eq!(t.id, platform.id);
        // A tenant's own template of the same pattern beats the platform's.
        let own = template(PhoneVendor::Polycom, "Zed", Some("VVX*"));
        let templates =
            crate::config_template::templates_for_tenant(vec![platform], vec![own.clone()]);
        let (t, _) = template_for(
            &templates,
            None,
            None,
            Some(PhoneVendor::Polycom),
            Some("VVX 250"),
        )
        .unwrap();
        assert_eq!(t.id, own.id);
    }

    #[test]
    fn a_device_gets_its_own_template_then_its_models_then_a_pick_by_its_names() {
        let starter = template(PhoneVendor::Polycom, "polycom-starter", Some("VVX*"));
        let special = template(PhoneVendor::Polycom, "vvx-special", Some("VVX 9*"));
        let templates = vec![starter.clone(), special.clone()];
        let sid = starter.id.to_string();
        let spid = special.id.to_string();

        // Free text that no pattern matches: nothing, as on D8.
        assert!(template_for(
            &templates,
            None,
            None,
            Some(PhoneVendor::Polycom),
            Some("Poly VVX 250")
        )
        .is_none());

        // The same phone named by the catalog: its name matches `VVX*`.
        let mut vvx = model(None, PhoneVendor::Polycom, "VVX 250", &["Poly VVX 250"]);
        let (t, how) =
            template_for(&templates, None, Some(&vvx), None, Some("Poly VVX 250")).unwrap();
        assert_eq!(
            (t.name.as_str(), how),
            ("polycom-starter", TemplateSource::Automatic)
        );

        // An alias can match a narrower pattern than the name.
        vvx.aliases.push("VVX 901".into());
        let (t, _) = template_for(&templates, None, Some(&vvx), None, None).unwrap();
        assert_eq!(t.name, "vvx-special");

        // The model's template, then the device's own.
        vvx.template_id = Some(sid.clone());
        let (t, how) = template_for(&templates, None, Some(&vvx), None, None).unwrap();
        assert_eq!(
            (t.name.as_str(), how),
            ("polycom-starter", TemplateSource::Model)
        );
        let (t, how) = template_for(&templates, Some(&spid), Some(&vvx), None, None).unwrap();
        assert_eq!(
            (t.name.as_str(), how),
            ("vvx-special", TemplateSource::Device)
        );

        // A device naming a template that is gone gets none.
        assert!(template_for(&templates, Some("tmpl-gone"), Some(&vvx), None, None).is_none());
    }
}
