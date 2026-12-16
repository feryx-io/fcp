//! `[snmp_agent]`: the read-only SNMP agent every service can run
//! (`docs/SNMP.md` §2.7, N5). Off by default. A node answers for itself;
//! the admin answers for the whole cluster and its active alarms.
//!
//! Started by the settings client of a node whose settings the admin
//! delivers, so changed live like the rest; a node running on its file
//! alone runs no agent.

use serde::{Deserialize, Serialize};

fn default_bind() -> String {
    "0.0.0.0:1161".into()
}

fn default_auth() -> String {
    "SHA-256".into()
}

fn default_privacy() -> String {
    "AES".into()
}

#[crate::section]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SnmpAgentSection {
    /// Answer SNMP polls on `bind`. Off by default.
    #[setting(node, live)]
    #[serde(default)]
    pub enabled: bool,
    /// The UDP address the agent listens on. Default `0.0.0.0:1161`
    /// (161 needs privileges a service does not have; a manager is told the
    /// port).
    #[setting(node, live)]
    #[serde(default = "default_bind")]
    pub bind: String,
    /// The SNMPv2c read community; unset, v2c is not answered. A community
    /// travels in clear: prefer the v3 user.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub community: Option<String>,
    /// The SNMPv3 user; unset, v3 is not answered. Requests are taken at its
    /// own level: `authPriv` with a privacy password, else `authNoPriv`.
    #[setting(service, live)]
    #[serde(default)]
    pub user: Option<String>,
    /// Its authentication: `SHA`, `SHA-224`, `SHA-256` (the default),
    /// `SHA-384` or `SHA-512`. MD5 is not offered.
    #[setting(service, live)]
    #[serde(default = "default_auth")]
    pub auth_protocol: String,
    /// Its authentication password, eight characters at least.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub auth_password: Option<String>,
    /// Its privacy: `AES` (AES-128, the default), `AES-192` or `AES-256`
    /// (Blumenthal key extension, as net-snmp's). DES is not offered.
    #[setting(service, live)]
    #[serde(default = "default_privacy")]
    pub priv_protocol: String,
    /// Its privacy password; unset, the user is `authNoPriv`.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub priv_password: Option<String>,
    /// `sysContact`.
    #[setting(platform, live)]
    #[serde(default)]
    pub contact: String,
    /// `sysLocation`.
    #[setting(node, live)]
    #[serde(default)]
    pub location: String,
}

impl Default for SnmpAgentSection {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: default_bind(),
            community: None,
            user: None,
            auth_protocol: default_auth(),
            auth_password: None,
            priv_protocol: default_privacy(),
            priv_password: None,
            contact: String::new(),
            location: String::new(),
        }
    }
}

impl SnmpAgentSection {
    /// The address to listen on.
    pub fn bind_address(&self) -> anyhow::Result<std::net::SocketAddr> {
        self.bind
            .parse()
            .map_err(|e| anyhow::anyhow!("[snmp_agent] bind {:?}: {e}", self.bind))
    }

    /// The v3 user, if one is set.
    pub fn usm_user(&self) -> anyhow::Result<Option<fcp_snmp::UsmUser>> {
        let Some(name) = self.user.as_deref().filter(|n| !n.is_empty()) else {
            return Ok(None);
        };
        let auth = fcp_snmp::AuthProtocol::ALL
            .into_iter()
            .find(|a| a.net_snmp_name().eq_ignore_ascii_case(&self.auth_protocol))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "[snmp_agent] auth_protocol {:?}: SHA, SHA-224, SHA-256, SHA-384 or SHA-512",
                    self.auth_protocol
                )
            })?;
        let password = self
            .auth_password
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("[snmp_agent] user {name} has no auth_password"))?;
        let privacy = match self.priv_password.as_deref().filter(|p| !p.is_empty()) {
            Some(p) => {
                let protocol = fcp_snmp::PrivProtocol::ALL
                    .into_iter()
                    .find(|x| x.net_snmp_name().eq_ignore_ascii_case(&self.priv_protocol))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "[snmp_agent] priv_protocol {:?}: AES, AES-192 or AES-256",
                            self.priv_protocol
                        )
                    })?;
                Some((protocol, p))
            }
            None => None,
        };
        fcp_snmp::UsmUser::new(name, auth, password, privacy)
            .map(Some)
            .map_err(|e| anyhow::anyhow!("[snmp_agent] user {name}: {e}"))
    }

    /// What is wrong with it, while it is on.
    pub fn check(&self) -> anyhow::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        self.bind_address()?;
        let user = self.usm_user()?;
        if user.is_none() && self.community.as_deref().is_none_or(str::is_empty) {
            anyhow::bail!("[snmp_agent] is enabled with neither a user nor a community");
        }
        Ok(())
    }
}
