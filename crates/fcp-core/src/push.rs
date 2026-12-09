//! Push: ringing a sleeping phone (`docs/PUSH.md`).
//!
//! A phone app that cannot keep its connection while it sleeps registers
//! with a push address (RFC 8599): the provider that wakes it (`pn-provider`,
//! APNs or FCM), the app at that provider (`pn-param`) and the device's
//! token (`pn-prid`). [`PushConfig`] is the `[push]` section of a node that
//! registers phones or rings them: the publisher's keys, and which apps they
//! can push to. A site holds no keys: its `[push]` names the same apps and a
//! [`PushRelayConfig`], and its pushes go up its link to the cloud
//! ([`RelayedPush`], `docs/PUSH.md` §2.4).

use serde::{Deserialize, Serialize};

/// Where a sleeping app is woken: RFC 8599's `pn-provider`, `pn-param` and
/// `pn-prid`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushAddress {
    /// `apns` or `fcm`.
    pub provider: String,
    /// The app at the provider: for APNs the team and the topic
    /// (`ABCDE12345.com.thevoiceguy.anvil.voip`), for FCM the project.
    pub param: String,
    /// The device's token at the provider.
    pub prid: String,
}

impl PushAddress {
    /// The token as it may be shown or logged: its first and last characters.
    pub fn shown_prid(&self) -> String {
        shorten(&self.prid)
    }
}

/// A token's first six and last four characters, enough to tell two apart.
pub fn shorten(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 12 {
        return "…".to_string();
    }
    let head: String = chars[..6].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

impl std::fmt::Debug for PushAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushAddress")
            .field("provider", &self.provider)
            .field("param", &self.param)
            .field("prid", &self.shown_prid())
            .finish()
    }
}

/// What a call's push says about the caller (`docs/PUSH.md` §2.3).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PushPayload {
    /// The caller's name and number, which the phone's call screen shows
    /// before the app has done anything.
    #[default]
    Full,
    /// Only the call: the caller stays off the providers' servers.
    Minimal,
}

/// `[push]`: the publisher's keys and how long a push binding lives.
#[fcp_settings_macros::section]
#[derive(Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PushConfig {
    /// The longest a push binding is kept (seconds): its app re-registers
    /// when it runs, and is woken when a call needs it. Seven days unless
    /// set.
    #[setting(platform, live)]
    #[serde(default)]
    pub max_expires: Option<u32>,
    /// What a call's push says about the caller: `full` (name and number)
    /// or `minimal` (only the call).
    #[setting(platform, live)]
    #[serde(default)]
    pub payload: PushPayload,
    /// Apple's push service, one entry per team.
    #[setting(
        content = "the platform's `push_apps`, keys sealed, at System › Push Apps (C9e)",
        secret
    )]
    #[serde(default)]
    pub apns: Vec<ApnsConfig>,
    /// Google's, one entry per project.
    #[setting(
        content = "the platform's `push_apps`, keys sealed, at System › Push Apps (C9e)",
        secret
    )]
    #[serde(default)]
    pub fcm: Vec<FcmConfig>,
    /// A site's: no keys here, each push sent up the site's link for the
    /// cloud to send. The apps above are listed without their keys.
    #[setting(
        content = "the platform's `push_apps`, its token sealed, at System › Push Apps (C9e)",
        secret
    )]
    #[serde(default)]
    pub relay: Option<PushRelayConfig>,
}

/// `[push.relay]`: where a site's pushes go, its link's `/push`.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushRelayConfig {
    pub url: String,
    /// The link's `[site] push_token` (or `${NAME}`).
    #[serde(default)]
    pub token: Option<String>,
}

impl std::fmt::Debug for PushRelayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushRelayConfig")
            .field("url", &self.url)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// A push a site sends up its link (`POST /push` on the link, then
/// `POST /link/v1/push` at the cloud, then `POST /push` on a call manager
/// with the keys): where to, and the message as `fcp-push` writes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayedPush {
    pub to: PushAddress,
    pub message: serde_json::Value,
}

impl RelayedPush {
    /// The tenant the message is for, which the cloud holds to the site's.
    pub fn tenant(&self) -> Option<&str> {
        self.message.get("tenant").and_then(|t| t.as_str())
    }
}

/// What came of a relayed push: `sent`, `gone` or `failed`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayedPushAnswer {
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl std::fmt::Debug for PushConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushConfig")
            .field("max_expires", &self.max_expires)
            .field("payload", &self.payload)
            .field("apns", &self.apns)
            .field("fcm", &self.fcm)
            .field("relay", &self.relay)
            .finish()
    }
}

/// One Apple team's key for VoIP pushes (token authentication).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApnsConfig {
    pub team_id: String,
    /// Required with a key; a relaying site has none.
    #[serde(default)]
    pub key_id: String,
    /// The `.p8` key: inline (sealed, or `${NAME}`) or in a file.
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub key_file: Option<String>,
    /// The topics this key pushes to: the app's bundle ID with `.voip`.
    pub topics: Vec<String>,
    /// Apple's development service, for builds signed for development.
    #[serde(default)]
    pub sandbox: bool,
    /// Where to send instead of Apple's service (`https://…`; `http://`
    /// speaks HTTP/2 without TLS): a stand-in, for tests.
    #[serde(default)]
    pub endpoint: Option<String>,
}

impl std::fmt::Debug for ApnsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApnsConfig")
            .field("team_id", &self.team_id)
            .field("key_id", &self.key_id)
            .field("key", &self.key.as_ref().map(|_| "<redacted>"))
            .field("key_file", &self.key_file)
            .field("topics", &self.topics)
            .field("sandbox", &self.sandbox)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

/// One Firebase project's service account.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FcmConfig {
    pub project_id: String,
    /// The service account's JSON: inline (sealed, or `${NAME}`) or in a
    /// file.
    #[serde(default)]
    pub service_account: Option<String>,
    #[serde(default)]
    pub service_account_file: Option<String>,
    /// Where to send instead of Google's service: a stand-in, for tests.
    /// (The token endpoint is the service account's own `token_uri`.)
    #[serde(default)]
    pub endpoint: Option<String>,
}

impl std::fmt::Debug for FcmConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FcmConfig")
            .field("project_id", &self.project_id)
            .field(
                "service_account",
                &self.service_account.as_ref().map(|_| "<redacted>"),
            )
            .field("service_account_file", &self.service_account_file)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

/// Seven days.
pub const DEFAULT_MAX_EXPIRES: u32 = 7 * 24 * 60 * 60;

/// Why a push address is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushRefusal {
    /// A `pn-provider` without the rest (400).
    Incomplete,
    /// A provider, or an app at it, this node has no key for (555).
    Unsupported,
}

impl PushConfig {
    /// Each entry has its key, and something to push to; a relaying site's
    /// entries have none.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(relay) = &self.relay {
            if relay.url.is_empty() {
                return Err("[push.relay] url is empty".into());
            }
            let keyed = self
                .apns
                .iter()
                .any(|a| a.key.is_some() || a.key_file.is_some() || a.endpoint.is_some())
                || self.fcm.iter().any(|f| {
                    f.service_account.is_some()
                        || f.service_account_file.is_some()
                        || f.endpoint.is_some()
                });
            if keyed {
                return Err(
                    "[push.relay]: the cloud holds the keys; list the apps without key, key_file, service_account or endpoint"
                        .into(),
                );
            }
            if let Some(apns) = self.apns.iter().find(|a| a.topics.is_empty()) {
                return Err(format!(
                    "[[push.apns]] team {}: topics is empty",
                    apns.team_id
                ));
            }
            return self.check_expires();
        }
        for apns in &self.apns {
            if apns.key_id.is_empty() {
                return Err(format!(
                    "[[push.apns]] team {}: key_id is empty",
                    apns.team_id
                ));
            }
            if apns.key.is_some() == apns.key_file.is_some() {
                return Err(format!(
                    "[[push.apns]] team {}: set one of key and key_file",
                    apns.team_id
                ));
            }
            if apns.topics.is_empty() {
                return Err(format!(
                    "[[push.apns]] team {}: topics is empty",
                    apns.team_id
                ));
            }
        }
        for fcm in &self.fcm {
            if fcm.service_account.is_some() == fcm.service_account_file.is_some() {
                return Err(format!(
                    "[[push.fcm]] project {}: set one of service_account and service_account_file",
                    fcm.project_id
                ));
            }
        }
        self.check_expires()
    }

    fn check_expires(&self) -> Result<(), String> {
        if self.max_expires == Some(0) {
            return Err("[push] max_expires must be above zero".into());
        }
        Ok(())
    }

    pub fn max_expires(&self) -> u32 {
        self.max_expires.unwrap_or(DEFAULT_MAX_EXPIRES)
    }

    /// The providers this node can push through, for `Feature-Caps`.
    pub fn providers(&self) -> Vec<&'static str> {
        let mut providers = Vec::new();
        if !self.apns.is_empty() {
            providers.push("apns");
        }
        if !self.fcm.is_empty() {
            providers.push("fcm");
        }
        providers
    }

    /// The APNs key for a `pn-param`: the team's ID, a dot, one of its
    /// topics.
    pub fn apns_for(&self, param: &str) -> Option<(&ApnsConfig, &str)> {
        self.apns.iter().find_map(|apns| {
            let topic = param
                .strip_prefix(apns.team_id.as_str())?
                .strip_prefix('.')?;
            apns.topics
                .iter()
                .find(|t| *t == topic)
                .map(|t| (apns, t.as_str()))
        })
    }

    /// The FCM project for a `pn-param`.
    pub fn fcm_for(&self, param: &str) -> Option<&FcmConfig> {
        self.fcm.iter().find(|f| f.project_id == param)
    }

    /// Whether this node can push to `address`.
    pub fn check(&self, address: &PushAddress) -> Result<(), PushRefusal> {
        if address.param.is_empty() || address.prid.is_empty() {
            return Err(PushRefusal::Incomplete);
        }
        let known = match address.provider.as_str() {
            "apns" => self.apns_for(&address.param).is_some(),
            "fcm" => self.fcm_for(&address.param).is_some(),
            _ => false,
        };
        if known {
            Ok(())
        } else {
            Err(PushRefusal::Unsupported)
        }
    }
}

// ---------------------------------------------------------------------------
// Push apps kept in the database (`docs/CONFIGURATION_IN_DATABASE.md` C9e)
// ---------------------------------------------------------------------------

/// What a row of `push_apps` is: an Apple team's key, a Firebase project's
/// service account, or a site's relay to its link. Its secret (the `.p8`
/// key, the service account's JSON, the relay's token) is kept apart in
/// [`PushApp::secret`], sealed at rest and never shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum PushAppEntry {
    Apns {
        team_id: String,
        /// Required with a key; a relaying site's has none.
        #[serde(default)]
        key_id: String,
        topics: Vec<String>,
        #[serde(default)]
        sandbox: bool,
        #[serde(default)]
        endpoint: Option<String>,
    },
    Fcm {
        project_id: String,
        #[serde(default)]
        endpoint: Option<String>,
    },
    /// A site's: its pushes sent to its link's `/push`.
    Relay { url: String },
}

impl PushAppEntry {
    /// `apns`, `fcm` or `relay`.
    pub fn provider(&self) -> &'static str {
        match self {
            PushAppEntry::Apns { .. } => "apns",
            PushAppEntry::Fcm { .. } => "fcm",
            PushAppEntry::Relay { .. } => "relay",
        }
    }

    /// What names it within its provider: the team, the project, or
    /// `relay` (there is one).
    pub fn app_id(&self) -> &str {
        match self {
            PushAppEntry::Apns { team_id, .. } => team_id,
            PushAppEntry::Fcm { project_id, .. } => project_id,
            PushAppEntry::Relay { .. } => "relay",
        }
    }

    /// Check one entry; `keyed` is whether it comes with its secret.
    pub fn validate(&self, keyed: bool) -> Result<(), String> {
        let crlf = |s: &str| s.contains(['\r', '\n']);
        match self {
            PushAppEntry::Apns {
                team_id,
                key_id,
                topics,
                ..
            } => {
                if team_id.trim().is_empty() || crlf(team_id) {
                    return Err("APNs: team_id is empty".into());
                }
                if topics.is_empty() || topics.iter().any(|t| t.trim().is_empty()) {
                    return Err(format!("APNs team {team_id}: topics is empty"));
                }
                if keyed && key_id.trim().is_empty() {
                    return Err(format!("APNs team {team_id}: key_id is empty"));
                }
            }
            PushAppEntry::Fcm { project_id, .. } => {
                if project_id.trim().is_empty() || crlf(project_id) {
                    return Err("FCM: project_id is empty".into());
                }
            }
            PushAppEntry::Relay { url } => {
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err("relay: url must be http:// or https://".into());
                }
            }
        }
        Ok(())
    }
}

/// A row of `push_apps`: the entry, its secret (opened as the store hands
/// it out; `None` for an app a site lists without a key), its id and times.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushApp {
    /// `push-<uuid>`.
    pub id: String,
    pub entry: PushAppEntry,
    #[serde(default)]
    pub secret: Option<String>,
    pub created_at: std::time::SystemTime,
    pub updated_at: std::time::SystemTime,
}

impl std::fmt::Debug for PushApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushApp")
            .field("id", &self.id)
            .field("entry", &self.entry)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl PushApp {
    pub fn new(entry: PushAppEntry, secret: Option<String>) -> Self {
        let now = std::time::SystemTime::now();
        Self {
            id: format!("push-{}", uuid::Uuid::new_v4()),
            entry,
            secret,
            created_at: now,
            updated_at: now,
        }
    }
}

/// `[push]` with the platform's stored apps: every stored one, and of the
/// file's those no stored one of its provider names (the file's until they
/// move, none once the import has taken them). A stored relay replaces the
/// file's. Push is on when the file has `[push]` or any app is stored.
pub fn with_stored(file: Option<&PushConfig>, apps: &[PushApp]) -> Option<PushConfig> {
    if apps.is_empty() {
        return file.cloned();
    }
    let mut push = file.cloned().unwrap_or_default();
    let mut apns = Vec::new();
    let mut fcm = Vec::new();
    let mut relay = None;
    for app in apps {
        match &app.entry {
            PushAppEntry::Apns {
                team_id,
                key_id,
                topics,
                sandbox,
                endpoint,
            } => apns.push(ApnsConfig {
                team_id: team_id.clone(),
                key_id: key_id.clone(),
                key: app.secret.clone(),
                key_file: None,
                topics: topics.clone(),
                sandbox: *sandbox,
                endpoint: endpoint.clone(),
            }),
            PushAppEntry::Fcm {
                project_id,
                endpoint,
            } => fcm.push(FcmConfig {
                project_id: project_id.clone(),
                service_account: app.secret.clone(),
                service_account_file: None,
                endpoint: endpoint.clone(),
            }),
            PushAppEntry::Relay { url } => {
                relay = Some(PushRelayConfig {
                    url: url.clone(),
                    token: app.secret.clone(),
                })
            }
        }
    }
    for a in push.apns.drain(..) {
        if !apns.iter().any(|s| s.team_id == a.team_id) {
            apns.push(a);
        }
    }
    for f in push.fcm.drain(..) {
        if !fcm.iter().any(|s| s.project_id == f.project_id) {
            fcm.push(f);
        }
    }
    push.apns = apns;
    push.fcm = fcm;
    if relay.is_some() {
        push.relay = relay;
    }
    Some(push)
}

/// The platform's push apps as this node last read them, shared by what is
/// made from them (the registrar's answer to a push address, the call
/// manager's sender); those watching are told when they change.
pub struct PushApps {
    rows: std::sync::RwLock<Vec<PushApp>>,
    changes: tokio::sync::watch::Sender<u64>,
}

impl Default for PushApps {
    fn default() -> Self {
        Self {
            rows: std::sync::RwLock::new(Vec::new()),
            changes: tokio::sync::watch::channel(0).0,
        }
    }
}

impl PushApps {
    pub fn rows(&self) -> Vec<PushApp> {
        self.rows.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Replace the rows; `true` when they differ (the watchers told).
    pub fn set(&self, rows: Vec<PushApp>) -> bool {
        {
            let mut held = self.rows.write().unwrap_or_else(|e| e.into_inner());
            if *held == rows {
                return false;
            }
            *held = rows;
        }
        self.changes.send_modify(|n| *n += 1);
        true
    }

    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// `[push]` as this node runs it: [`with_stored`] with the rows held.
    pub fn effective(&self, file: Option<&PushConfig>) -> Option<PushConfig> {
        with_stored(file, &self.rows())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> PushConfig {
        toml::from_str(
            r#"
            [[apns]]
            team_id = "ABCDE12345"
            key_id = "XYZ987"
            key = "secret"
            topics = ["com.thevoiceguy.anvil.voip"]

            [[fcm]]
            project_id = "anvil-12345"
            service_account_file = "/etc/fcp/fcm.json"
            "#,
        )
        .unwrap()
    }

    fn address(provider: &str, param: &str, prid: &str) -> PushAddress {
        PushAddress {
            provider: provider.into(),
            param: param.into(),
            prid: prid.into(),
        }
    }

    #[test]
    fn an_app_is_known_by_its_team_and_topic_or_its_project() {
        let c = config();
        assert!(c.validate().is_ok());
        assert_eq!(c.providers(), ["apns", "fcm"]);
        assert_eq!(c.max_expires(), DEFAULT_MAX_EXPIRES);
        let token = "0123456789abcdef0123";
        assert_eq!(
            c.check(&address(
                "apns",
                "ABCDE12345.com.thevoiceguy.anvil.voip",
                token
            )),
            Ok(())
        );
        assert_eq!(c.check(&address("fcm", "anvil-12345", token)), Ok(()));
        for (provider, param) in [
            ("apns", "OTHERTEAM1.com.thevoiceguy.anvil.voip"),
            ("apns", "ABCDE12345.com.thevoiceguy.anvil"),
            ("fcm", "another-project"),
            ("webpush", "anything"),
        ] {
            assert_eq!(
                c.check(&address(provider, param, token)),
                Err(PushRefusal::Unsupported),
                "{provider} {param}"
            );
        }
        assert_eq!(
            c.check(&address("fcm", "anvil-12345", "")),
            Err(PushRefusal::Incomplete)
        );
    }

    #[test]
    fn a_key_is_required_once_and_kept_out_of_logs() {
        let both: PushConfig = toml::from_str(
            r#"
            [[apns]]
            team_id = "T"
            key_id = "K"
            key = "inline"
            key_file = "/k.p8"
            topics = ["a.voip"]
            "#,
        )
        .unwrap();
        assert!(both.validate().is_err());
        let none: PushConfig = toml::from_str(
            r#"
            [[fcm]]
            project_id = "p"
            "#,
        )
        .unwrap();
        assert!(none.validate().is_err());
        let shown = format!("{:?}", config());
        assert!(!shown.contains("secret"), "{shown}");
        assert!(toml::from_str::<PushConfig>("unknown = 1").is_err());
    }

    #[test]
    fn a_site_lists_the_apps_without_keys_and_relays() {
        let site: PushConfig = toml::from_str(
            r#"
            [relay]
            url = "http://fcp-link:8090/push"
            token = "secret-token"

            [[apns]]
            team_id = "ABCDE12345"
            topics = ["com.thevoiceguy.anvil.voip"]

            [[fcm]]
            project_id = "anvil-12345"
            "#,
        )
        .unwrap();
        assert!(site.validate().is_ok(), "{:?}", site.validate());
        assert_eq!(site.providers(), ["apns", "fcm"]);
        let token = "0123456789abcdef0123";
        assert_eq!(site.check(&address("fcm", "anvil-12345", token)), Ok(()));
        assert!(!format!("{site:?}").contains("secret-token"));
        // Keys at a site are refused: they stay in the cloud.
        let keyed: PushConfig = toml::from_str(
            r#"
            [relay]
            url = "http://fcp-link:8090/push"
            [[fcm]]
            project_id = "anvil-12345"
            service_account_file = "/etc/fcp/fcm.json"
            "#,
        )
        .unwrap();
        assert!(keyed.validate().is_err());
        // Without a relay, a team needs its key's id.
        let no_key_id: PushConfig = toml::from_str(
            r#"
            [[apns]]
            team_id = "T"
            key = "k"
            topics = ["a.voip"]
            "#,
        )
        .unwrap();
        assert!(no_key_id.validate().is_err());
    }

    #[test]
    fn a_token_is_shown_by_its_ends() {
        let a = address("fcm", "p", "dA1b2C3d4E5f6G7h8I9j");
        assert_eq!(a.shown_prid(), "dA1b2C…8I9j");
        assert!(!format!("{a:?}").contains("dA1b2C3d4E5f6G7h8I9j"));
        assert_eq!(shorten("short"), "…");
    }

    #[test]
    fn stored_apps_stand_beside_the_files_of_other_names() {
        let file = config();
        let stored = vec![
            PushApp::new(
                PushAppEntry::Apns {
                    team_id: "ABCDE12345".into(),
                    key_id: "STORED".into(),
                    topics: vec!["com.example.voip".into()],
                    sandbox: true,
                    endpoint: None,
                },
                Some("stored-key".into()),
            ),
            PushApp::new(
                PushAppEntry::Fcm {
                    project_id: "other".into(),
                    endpoint: None,
                },
                Some("{}".into()),
            ),
        ];
        let push = with_stored(Some(&file), &stored).unwrap();
        assert_eq!(push.apns.len(), 1);
        assert_eq!(push.apns[0].key_id, "STORED");
        assert_eq!(push.apns[0].key.as_deref(), Some("stored-key"));
        let projects: Vec<&str> = push.fcm.iter().map(|f| f.project_id.as_str()).collect();
        assert_eq!(projects, ["other", "anvil-12345"]);
        assert!(with_stored(None, &[]).is_none());
        assert!(
            with_stored(None, &stored).is_some(),
            "stored apps turn push on"
        );
        assert!(!format!("{:?}", stored[0]).contains("stored-key"));
        let apps = PushApps::default();
        assert!(apps.set(stored.clone()));
        assert!(!apps.set(stored));
        assert!(PushAppEntry::Relay {
            url: "ftp://x".into()
        }
        .validate(true)
        .is_err());
    }
}
