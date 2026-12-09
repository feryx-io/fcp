//! Access rules: which addresses a service's SIP port answers, kept as rows
//! of `sip_source_rules` naming the service
//! (`docs/CONFIGURATION_IN_DATABASE.md` C9d2).
//!
//! An SBC's `[core.security] signaling_acl` and a call manager's
//! `[security] acl` are [`IpAcl`]s: entries tried in order, the first that
//! matches deciding, then a default. The table has no order: an address
//! is decided by the **most specific** rule that matches it, a deny before
//! an allow of the same network, and an address no rule matches is
//! admitted. The two say the same thing once an entry that an earlier one
//! contains is dropped (it could never decide), because networks either
//! nest or are apart: of the entries left that match an address, each more
//! specific one came first. A default of `Deny` becomes a deny of
//! `0.0.0.0/0` and of `::/0`, unless an entry already covers the whole
//! family. [`from_acl`] and [`to_acl`] translate; a randomized test holds
//! them to deciding every address the same.
//!
//! A node reads its service's rules before its port opens, and again when
//! the admin says they changed (`system.config_changed` for
//! [`ENTITY`]) and on a backstop timer. Each read is kept beside the
//! node's last-known-good settings file, so a node that cannot read the
//! table at start runs on what it last read, says so in its log and on its
//! beacon ([`AccessRules::check`]), and refuses to start only when it has
//! neither and its list has moved; one whose list has not moved starts on
//! its file's list, said the same way.
//!
//! The file's list is checked too, an address either refuses being
//! refused: until the move is recorded as the configuration's own key, and
//! after it, on a node taking its settings from the admin, as the file
//! held it at start ([`AccessRules::with_file`]) for as long as it stays
//! in the file. That is drift (reported, to be removed), but applied: a
//! second node whose list differed from the one the table took would
//! otherwise admit what it refused before.

use crate::edge::{AclAction, IpAcl, IpAclEntry};
use async_trait::async_trait;
use ipnetwork::IpNetwork;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

/// What `system.config_changed` names when access rules change.
pub const ENTITY: &str = "sip_source_rule";

/// One access rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessRule {
    pub network: IpNetwork,
    pub action: AclAction,
}

/// The networks of one family that `network`'s address belongs to.
fn same_family(a: &IpNetwork, b: &IpNetwork) -> bool {
    matches!(
        (a, b),
        (IpNetwork::V4(_), IpNetwork::V4(_)) | (IpNetwork::V6(_), IpNetwork::V6(_))
    )
}

/// Whether `outer` holds every address of `inner`.
fn contains(outer: &IpNetwork, inner: &IpNetwork) -> bool {
    same_family(outer, inner) && outer.prefix() <= inner.prefix() && outer.contains(inner.network())
}

/// The same network written plainly (`10.0.0.5/8` is `10.0.0.0/8`).
fn canonical(n: IpNetwork) -> IpNetwork {
    IpNetwork::new(n.network(), n.prefix()).unwrap_or(n)
}

/// An ordered list made rules: entries an earlier one contains dropped,
/// and a `Deny` default a deny of each family's whole space unless an
/// entry covers it already. Entries that do not parse are skipped, as
/// [`IpAcl::evaluate`] skips them.
pub fn from_acl(acl: &IpAcl) -> Vec<AccessRule> {
    let mut kept: Vec<AccessRule> = Vec::new();
    for entry in &acl.rules {
        let Ok(network) = entry.cidr.parse::<IpNetwork>() else {
            continue;
        };
        let network = canonical(network);
        if kept.iter().any(|k| contains(&k.network, &network)) {
            continue;
        }
        kept.push(AccessRule {
            network,
            action: entry.action,
        });
    }
    if acl.default_action == AclAction::Deny {
        for all in ["0.0.0.0/0", "::/0"] {
            let all: IpNetwork = all.parse().expect("a network");
            if !kept.iter().any(|k| contains(&k.network, &all)) {
                kept.push(AccessRule {
                    network: all,
                    action: AclAction::Deny,
                });
            }
        }
    }
    kept
}

/// Rules made an ordered list: the most specific first, a deny before an
/// allow of the same length, admitting what none matches.
pub fn to_acl(rules: &[AccessRule]) -> IpAcl {
    let mut rules = rules.to_vec();
    rules.sort_by(|a, b| {
        b.network
            .prefix()
            .cmp(&a.network.prefix())
            .then_with(|| deny_first(a.action).cmp(&deny_first(b.action)))
    });
    IpAcl {
        rules: rules
            .into_iter()
            .map(|r| IpAclEntry {
                cidr: r.network.to_string(),
                action: r.action,
                description: None,
            })
            .collect(),
        default_action: AclAction::Allow,
    }
}

fn deny_first(action: AclAction) -> u8 {
    match action {
        AclAction::Deny => 0,
        AclAction::Allow => 1,
    }
}

/// Where a node reads its service's access rules.
#[async_trait]
pub trait AccessRuleSource: Send + Sync {
    async fn access_rules(&self, service: &str) -> anyhow::Result<Vec<AccessRule>>;
}

/// The table, through the sign-in security store: the rules naming the
/// service and still in force.
pub struct StoredAccessRules(pub Arc<dyn fcp_core::sign_in_security::SignInSecurityStore>);

#[async_trait]
impl AccessRuleSource for StoredAccessRules {
    async fn access_rules(&self, service: &str) -> anyhow::Result<Vec<AccessRule>> {
        use fcp_core::sign_in_security::RuleAction;
        let now = unix_now();
        Ok(self
            .0
            .list_source_rules()
            .await?
            .into_iter()
            .filter(|r| r.service.as_deref() == Some(service))
            .filter(|r| r.rule.expires_at.is_none_or(|end| now < end))
            .map(|r| AccessRule {
                network: r.rule.network,
                action: match r.rule.action {
                    RuleAction::Allow => AclAction::Allow,
                    RuleAction::Deny => AclAction::Deny,
                },
            })
            .collect())
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The copy kept beside the settings file.
#[derive(Debug, Serialize, Deserialize)]
struct Saved {
    service: String,
    /// Unix seconds.
    saved_at: u64,
    rules: Vec<AccessRule>,
}

/// The saved copy's place: beside the node's last-known-good settings
/// file (`<node>.settings.json` → `<node>.access-rules.json`).
pub fn saved_path(settings_cache: &std::path::Path, node: &str) -> PathBuf {
    settings_cache.with_file_name(format!("{node}.access-rules.json"))
}

/// A service's access rules as this node holds them.
pub struct AccessRules {
    service: String,
    source: Option<Arc<dyn AccessRuleSource>>,
    saved: Option<PathBuf>,
    acl: RwLock<Arc<IpAcl>>,
    rules: RwLock<Vec<AccessRule>>,
    /// Why the node runs on its saved copy, while it does.
    fallback: RwLock<Option<String>>,
    /// The file's list as it was at start, still checked after the move.
    file: Option<IpAcl>,
}

impl AccessRules {
    /// None: a node that keeps no table and has nothing saved.
    pub fn none(service: &str) -> Arc<Self> {
        Arc::new(Self {
            service: service.to_string(),
            source: None,
            saved: None,
            acl: RwLock::new(Arc::new(IpAcl::default())),
            rules: RwLock::new(Vec::new()),
            fallback: RwLock::new(None),
            file: None,
        })
    }

    /// Check the file's list as it was at start too (a node taking its
    /// settings from the admin, whose configuration drops the list once it
    /// has moved). A list that refuses nobody is left out. Call before the
    /// rules are shared.
    pub fn with_file(self: Arc<Self>, file: Option<IpAcl>) -> Arc<Self> {
        let file = file.filter(|f| !(f.rules.is_empty() && f.default_action == AclAction::Allow));
        match Arc::try_unwrap(self) {
            Ok(mut this) => {
                this.file = file;
                Arc::new(this)
            }
            Err(shared) => {
                warn!("Access rules: the file's list came after the rules were shared; not kept");
                shared
            }
        }
    }

    /// Read before the port opens: the table, else the saved copy. A node
    /// with neither refuses to start; so does one without a table whose
    /// list has moved there (`moved`) and that has nothing saved, rather
    /// than run with no list.
    pub async fn start(
        service: &str,
        source: Option<Arc<dyn AccessRuleSource>>,
        saved: Option<PathBuf>,
        moved: bool,
    ) -> anyhow::Result<Arc<Self>> {
        let this = Arc::new(Self {
            service: service.to_string(),
            source,
            saved,
            acl: RwLock::new(Arc::new(IpAcl::default())),
            rules: RwLock::new(Vec::new()),
            fallback: RwLock::new(None),
            file: None,
        });
        let read = match &this.source {
            Some(source) => Some(source.access_rules(service).await),
            None => None,
        };
        match read {
            Some(Ok(rules)) => {
                info!(
                    service,
                    rules = rules.len(),
                    "Access rules read from sip_source_rules"
                );
                this.set(rules);
            }
            Some(Err(e)) => match this.read_saved() {
                Some(saved) => {
                    let why = format!(
                        "sip_source_rules could not be read ({e}); running on the access rules \
                         saved at {}",
                        saved.saved_at
                    );
                    warn!(service, saved_at = saved.saved_at, error = %e,
                        "Access rules: the table could not be read; running on the saved copy");
                    *this.fallback.write().unwrap_or_else(|e| e.into_inner()) = Some(why);
                    this.apply(saved.rules);
                }
                None if moved => anyhow::bail!(
                    "access rules: this node's address list moved to sip_source_rules, which \
                     could not be read ({e}), and it has no saved copy ({}); it does not start \
                     without its address list",
                    this.saved_display()
                ),
                None => {
                    // Not moved: the file's list is the node's, checked as
                    // the configuration's key; the table's, if it has any,
                    // are picked up once it reads.
                    let why = format!(
                        "sip_source_rules could not be read ({e}) and nothing is saved; running \
                         on the file's list alone until it is read"
                    );
                    warn!(service, error = %e,
                        "Access rules: the table could not be read and nothing is saved; the file's list alone until it is");
                    *this.fallback.write().unwrap_or_else(|e| e.into_inner()) = Some(why);
                }
            },
            None => match this.read_saved() {
                Some(saved) => {
                    let why = format!(
                        "this node keeps no database; running on the access rules saved at {}",
                        saved.saved_at
                    );
                    warn!(
                        service,
                        saved_at = saved.saved_at,
                        "Access rules: no database here; running on the saved copy"
                    );
                    *this.fallback.write().unwrap_or_else(|e| e.into_inner()) = Some(why);
                    this.apply(saved.rules);
                }
                None if moved => anyhow::bail!(
                    "access rules: this node's address list moved to sip_source_rules, which it \
                     cannot read without a database, and it has no saved copy ({}); give it its \
                     database",
                    this.saved_display()
                ),
                None => {}
            },
        }
        Ok(this)
    }

    fn saved_display(&self) -> String {
        self.saved
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "none kept".into())
    }

    fn read_saved(&self) -> Option<Saved> {
        let path = self.saved.as_ref()?;
        let text = std::fs::read_to_string(path).ok()?;
        match serde_json::from_str::<Saved>(&text) {
            Ok(saved) if saved.service == self.service => Some(saved),
            Ok(_) => None,
            Err(e) => {
                warn!(path = %path.display(), error = %e, "Access rules: the saved copy does not read");
                None
            }
        }
    }

    fn save(&self, rules: &[AccessRule]) {
        let Some(path) = &self.saved else {
            return;
        };
        let saved = Saved {
            service: self.service.clone(),
            saved_at: unix_now(),
            rules: rules.to_vec(),
        };
        let write = || -> anyhow::Result<()> {
            let text = serde_json::to_string_pretty(&saved)?;
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, path)?;
            Ok(())
        };
        if let Err(e) = write() {
            warn!(path = %path.display(), error = %e, "Access rules: the saved copy could not be written");
        }
    }

    fn apply(&self, rules: Vec<AccessRule>) -> bool {
        let mut held = self.rules.write().unwrap_or_else(|e| e.into_inner());
        if *held == rules {
            return false;
        }
        *self.acl.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(to_acl(&rules));
        *held = rules;
        true
    }

    /// Rules read from the table: held, saved, and the fallback over.
    fn set(&self, rules: Vec<AccessRule>) -> bool {
        self.save(&rules);
        *self.fallback.write().unwrap_or_else(|e| e.into_inner()) = None;
        self.apply(rules)
    }

    /// Read the table again; what is held stands when it cannot be read.
    pub async fn refresh(&self) {
        let Some(source) = &self.source else {
            return;
        };
        match source.access_rules(&self.service).await {
            Ok(rules) => {
                let count = rules.len();
                if self.set(rules) {
                    info!(
                        service = %self.service,
                        rules = count,
                        "Access rules changed; this node's port goes by them now"
                    );
                }
            }
            Err(e) => {
                warn!(service = %self.service, error = %e,
                    "Access rules: the table could not be read; the rules held stand");
            }
        }
    }

    /// The list in force from the table.
    pub fn acl(&self) -> Arc<IpAcl> {
        Arc::clone(&self.acl.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// The rules in force from the table.
    pub fn rules(&self) -> Vec<AccessRule> {
        self.rules.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Whether the table's rules, or the file's list kept from start,
    /// refuse `peer`.
    pub fn denies(&self, peer: IpAddr) -> bool {
        self.acl().evaluate(peer) == AclAction::Deny
            || self
                .file
                .as_ref()
                .is_some_and(|f| f.evaluate(peer) == AclAction::Deny)
    }

    /// For the beacon: failing while the node runs on its saved copy.
    pub fn check(&self) -> Result<(), String> {
        match &*self.fallback.read().unwrap_or_else(|e| e.into_inner()) {
            Some(why) => Err(why.clone()),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng};
    use std::sync::atomic::{AtomicBool, Ordering};

    fn entry(cidr: &str, action: AclAction) -> IpAclEntry {
        IpAclEntry {
            cidr: cidr.into(),
            action,
            description: None,
        }
    }

    /// A network drawn small enough that networks nest and repeat.
    fn random_network(rng: &mut impl Rng) -> String {
        if rng.gen_bool(0.75) {
            let prefix = [0u8, 8, 16, 24, 28, 32][rng.gen_range(0..6)];
            let ip = std::net::Ipv4Addr::new(
                10,
                rng.gen_range(0..3),
                rng.gen_range(0..3),
                rng.gen_range(0..20),
            );
            format!("{ip}/{prefix}")
        } else {
            let prefix = [0u8, 16, 64, 120, 128][rng.gen_range(0..5)];
            let ip = std::net::Ipv6Addr::new(
                0xfd00,
                rng.gen_range(0..2),
                0,
                0,
                0,
                0,
                0,
                rng.gen_range(0..20),
            );
            format!("{ip}/{prefix}")
        }
    }

    fn random_address(rng: &mut impl Rng) -> IpAddr {
        if rng.gen_bool(0.75) {
            if rng.gen_bool(0.1) {
                IpAddr::from([192, 0, 2, rng.gen_range(0..255)])
            } else {
                IpAddr::from([
                    10,
                    rng.gen_range(0..4),
                    rng.gen_range(0..4),
                    rng.gen_range(0..24),
                ])
            }
        } else if rng.gen_bool(0.1) {
            "2001:db8::1".parse().unwrap()
        } else {
            IpAddr::from(std::net::Ipv6Addr::new(
                0xfd00,
                rng.gen_range(0..3),
                0,
                0,
                0,
                0,
                0,
                rng.gen_range(0..24),
            ))
        }
    }

    #[test]
    fn a_translated_list_decides_every_address_as_the_file_did() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x0c9d2);
        for _ in 0..3_000 {
            let acl = IpAcl {
                rules: (0..rng.gen_range(0..8))
                    .map(|_| {
                        let action = if rng.gen_bool(0.5) {
                            AclAction::Deny
                        } else {
                            AclAction::Allow
                        };
                        entry(&random_network(&mut rng), action)
                    })
                    .collect(),
                default_action: if rng.gen_bool(0.5) {
                    AclAction::Deny
                } else {
                    AclAction::Allow
                },
            };
            let rules = from_acl(&acl);
            let rebuilt = to_acl(&rules);
            assert_eq!(rebuilt.default_action, AclAction::Allow);
            for _ in 0..200 {
                let ip = random_address(&mut rng);
                assert_eq!(
                    acl.evaluate(ip),
                    rebuilt.evaluate(ip),
                    "{ip} under {acl:?}, translated {rules:?}"
                );
            }
            // Through the table and back again changes nothing more.
            let key = |r: &AccessRule| (r.network.prefix(), r.network.to_string());
            let mut back = from_acl(&rebuilt);
            back.sort_by_key(key);
            let mut again = rules.clone();
            again.sort_by_key(key);
            assert_eq!(back, again);
        }
    }

    #[test]
    fn a_default_deny_list_stays_default_deny() {
        let acl = IpAcl {
            rules: vec![entry("10.0.0.0/8", AclAction::Allow)],
            default_action: AclAction::Deny,
        };
        let rules = from_acl(&acl);
        assert_eq!(
            rules,
            vec![
                AccessRule {
                    network: "10.0.0.0/8".parse().unwrap(),
                    action: AclAction::Allow
                },
                AccessRule {
                    network: "0.0.0.0/0".parse().unwrap(),
                    action: AclAction::Deny
                },
                AccessRule {
                    network: "::/0".parse().unwrap(),
                    action: AclAction::Deny
                },
            ]
        );
        let rebuilt = to_acl(&rules);
        assert_eq!(
            rebuilt.evaluate("192.0.2.1".parse().unwrap()),
            AclAction::Deny
        );
        assert_eq!(
            rebuilt.evaluate("2001:db8::1".parse().unwrap()),
            AclAction::Deny
        );
        assert_eq!(
            rebuilt.evaluate("10.1.2.3".parse().unwrap()),
            AclAction::Allow
        );
        // A family the list covers whole needs no deny of its own.
        let acl = IpAcl {
            rules: vec![entry("0.0.0.0/0", AclAction::Allow)],
            default_action: AclAction::Deny,
        };
        assert_eq!(from_acl(&acl).len(), 2);
    }

    #[test]
    fn a_deny_wins_a_tie_in_the_table() {
        let rules = vec![
            AccessRule {
                network: "10.0.0.0/8".parse().unwrap(),
                action: AclAction::Allow,
            },
            AccessRule {
                network: "10.0.0.0/8".parse().unwrap(),
                action: AclAction::Deny,
            },
        ];
        assert_eq!(
            to_acl(&rules).evaluate("10.1.1.1".parse().unwrap()),
            AclAction::Deny
        );
    }

    struct Flaky {
        down: AtomicBool,
        rules: RwLock<Vec<AccessRule>>,
    }

    #[async_trait]
    impl AccessRuleSource for Flaky {
        async fn access_rules(&self, _service: &str) -> anyhow::Result<Vec<AccessRule>> {
            if self.down.load(Ordering::SeqCst) {
                anyhow::bail!("the database is down");
            }
            Ok(self.rules.read().unwrap().clone())
        }
    }

    #[tokio::test]
    async fn a_node_that_cannot_read_the_table_starts_on_its_saved_copy() {
        let dir = tempfile::tempdir().unwrap();
        let saved = saved_path(&dir.path().join("sbc-1.settings.json"), "sbc-1");
        let deny = AccessRule {
            network: "198.51.100.0/24".parse().unwrap(),
            action: AclAction::Deny,
        };
        let source = Arc::new(Flaky {
            down: AtomicBool::new(true),
            rules: RwLock::new(vec![deny.clone()]),
        });

        // Neither the table nor a copy, its list not moved: it starts on
        // its file's list, said on its beacon.
        let alone = AccessRules::start(
            "sbc",
            Some(Arc::clone(&source) as Arc<dyn AccessRuleSource>),
            Some(saved.clone()),
            false,
        )
        .await
        .unwrap();
        assert!(alone.check().unwrap_err().contains("file's list alone"));
        assert!(!saved.exists());

        // Moved, with neither the table nor a copy: it does not start.
        let refused = AccessRules::start(
            "sbc",
            Some(Arc::clone(&source) as Arc<dyn AccessRuleSource>),
            Some(saved.clone()),
            true,
        )
        .await;
        assert!(refused.is_err());

        // Read once: saved.
        source.down.store(false, Ordering::SeqCst);
        let rules = AccessRules::start(
            "sbc",
            Some(Arc::clone(&source) as Arc<dyn AccessRuleSource>),
            Some(saved.clone()),
            true,
        )
        .await
        .unwrap();
        assert!(rules.denies("198.51.100.7".parse().unwrap()));
        assert!(rules.check().is_ok());
        assert!(saved.exists());

        // The table unreadable at the next start: the saved copy, said so.
        source.down.store(true, Ordering::SeqCst);
        let rules = AccessRules::start(
            "sbc",
            Some(Arc::clone(&source) as Arc<dyn AccessRuleSource>),
            Some(saved.clone()),
            true,
        )
        .await
        .unwrap();
        assert!(rules.denies("198.51.100.7".parse().unwrap()));
        assert!(rules.check().unwrap_err().contains("saved"));

        // A refresh that fails keeps what is held; one that reads ends the
        // fallback and takes the change.
        rules.refresh().await;
        assert!(rules.denies("198.51.100.7".parse().unwrap()));
        source.down.store(false, Ordering::SeqCst);
        source.rules.write().unwrap().clear();
        rules.refresh().await;
        assert!(!rules.denies("198.51.100.7".parse().unwrap()));
        assert!(rules.check().is_ok());

        // Another service's copy is not this one's.
        source.down.store(true, Ordering::SeqCst);
        assert!(AccessRules::start(
            "call-manager",
            Some(Arc::clone(&source) as Arc<dyn AccessRuleSource>),
            Some(saved.clone()),
            true,
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn a_node_without_a_table_never_runs_with_no_list_after_the_move() {
        let dir = tempfile::tempdir().unwrap();
        let saved = saved_path(&dir.path().join("cm.settings.json"), "cm");
        // Not moved: its file's list is the list.
        let rules = AccessRules::start("call-manager", None, Some(saved.clone()), false)
            .await
            .unwrap();
        assert!(rules.rules().is_empty());
        // The file's list kept from start refuses beside the table.
        let rules = rules.with_file(Some(IpAcl {
            rules: vec![entry("203.0.113.0/24", AclAction::Deny)],
            default_action: AclAction::Allow,
        }));
        assert!(rules.denies("203.0.113.9".parse().unwrap()));
        assert!(!rules.denies("192.0.2.9".parse().unwrap()));
        // Moved, nothing saved: refused.
        assert!(
            AccessRules::start("call-manager", None, Some(saved.clone()), true)
                .await
                .is_err()
        );
    }
}
