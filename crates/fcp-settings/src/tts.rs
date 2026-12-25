use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Top-level configuration for fcp-tts.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TtsServerConfig {
    /// What this node calls itself in cluster membership.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,
    /// Where the speech API listens.
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,
    /// Who may call the speech API.
    #[setting(section)]
    #[serde(default)]
    pub auth: AuthSection,
    /// Speech synthesis: the providers spoken with, the cache, and the defaults
    /// a request naming none gets.
    #[setting(section)]
    #[serde(default)]
    pub tts: TtsSection,
    /// Speech recognition, served at `/v1/transcribe` and
    /// `/v1/transcribe/stream` (`docs/SPEECH.md`).
    #[setting(section)]
    #[serde(default)]
    pub stt: SttSection,
    /// How the node logs.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,
    /// Cluster membership, and the Redis the node's service beacon is written
    /// to (`docs/SERVICES.md`).
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,
    /// Tenants' speech settings (`docs/TENANT_SPEECH.md`): without a database
    /// every tenant is spoken with the defaults below.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C8).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,

    /// The read-only SNMP agent (`docs/SNMP.md` §2.7).
    #[setting(section)]
    #[serde(default)]
    pub snmp_agent: crate::snmp_agent::SnmpAgentSection,
}

/// Where tenants' speech settings are read.
#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageSection {
    /// The platform's PostgreSQL, where tenants' speech settings, accounts,
    /// usage and caps are read; `FCP_TTS_DATABASE_URL` wins. Unset, every
    /// tenant is spoken with this file's providers and defaults, and nothing is
    /// counted.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub database_url: Option<String>,
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// The kind of service this node is in cluster membership, `tts`: leave it
    /// unset.
    #[setting(bootstrap)]
    #[serde(default = "default_service_type")]
    pub service_type: String,
    /// This node's id: its row on the Services page and its layer in the store.
    #[setting(bootstrap, default = "tts-<random UUID>")]
    #[serde(default = "default_node_id")]
    pub node_id: String,
}

fn default_service_type() -> String {
    "tts".to_string()
}
fn default_node_id() -> String {
    format!("tts-{}", uuid::Uuid::new_v4().simple())
}

impl Default for ServiceSection {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            node_id: default_node_id(),
        }
    }
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Where the speech API (`/v1/synthesize`, `/v1/transcribe`, health)
    /// listens. Loopback by default.
    #[setting(node, live = "connections", format = "address")]
    #[serde(default = "default_http_bind")]
    pub bind_address: String,
}

fn default_http_bind() -> String {
    "127.0.0.1:8093".to_string()
}

impl Default for HttpSection {
    fn default() -> Self {
        Self {
            bind_address: default_http_bind(),
        }
    }
}

// ---------------------------------------------------------------------------
// Auth
// ---------------------------------------------------------------------------

#[crate::section]
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuthSection {
    /// Bearer tokens a caller must present (a call manager's or the IVR's
    /// `tts_remote_token`); several may be listed, to rotate one. With none,
    /// `allow_unauthenticated` must be set.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub tokens: Vec<String>,
    /// Serve callers without a token; meant for a loopback bind, and warned of
    /// on any other. Off by default.
    #[setting(service, live)]
    #[serde(default)]
    pub allow_unauthenticated: bool,
}

// ---------------------------------------------------------------------------
// TTS
// ---------------------------------------------------------------------------

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TtsSection {
    /// The provider (by `name` in `providers`) a request naming none is spoken
    /// with, when the tenant has chosen none of its own.
    #[setting(service, live = "requests")]
    #[serde(default = "default_provider_name")]
    pub default_provider: String,

    /// Where synthesized audio is cached on this node, shared by every
    /// provider.
    #[setting(
        node,
        restart = "every provider's cache is opened at startup, and the beacon measures it", because = directory,
        format = "path"
    )]
    #[serde(default = "default_cache_dir")]
    pub cache_dir: PathBuf,

    /// The most each provider's cache may hold, in megabytes. A tenant's own
    /// account caches under `accounts/<id>` with a tenth of it, at least 50.
    #[setting(node, live = "requests")]
    #[serde(default = "default_cache_max_size_mb")]
    pub cache_max_size_mb: usize,

    /// The language (BCP 47, e.g. `en-US`) a request naming none is spoken in.
    #[setting(service, live = "requests")]
    #[serde(default = "default_language")]
    pub default_language: String,

    /// The voice a request naming none is spoken in; unset, the provider's own
    /// default.
    #[setting(service, live = "requests")]
    #[serde(default)]
    pub default_voice: Option<String>,

    /// The platform's speech providers, each `[[tts.providers]]` with a `name`,
    /// a `type` (`piper`, `local`/`kokoro`, `openai`, `google_cloud`,
    /// `elevenlabs`, `azure`, `aws_polly`) and that type's keys.
    #[setting(
        content = "platform rows of `speech_accounts`, keys sealed, at Speech › Platform providers (C9e)"
    )]
    #[serde(default)]
    pub providers: Vec<ProviderEntry>,
}

fn default_provider_name() -> String {
    "piper".to_string()
}
fn default_cache_dir() -> PathBuf {
    PathBuf::from("/tmp/fcp/tts_cache")
}
fn default_cache_max_size_mb() -> usize {
    1000
}
fn default_language() -> String {
    "en-US".to_string()
}

impl Default for TtsSection {
    fn default() -> Self {
        Self {
            default_provider: default_provider_name(),
            cache_dir: default_cache_dir(),
            cache_max_size_mb: default_cache_max_size_mb(),
            default_language: default_language(),
            default_voice: None,
            providers: Vec::new(),
        }
    }
}

/// A named TTS provider entry in the configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderEntry {
    /// Logical name used to reference this provider (e.g. "kokoro", "openai-prod").
    pub name: String,

    /// Provider type: `piper`, `local`/`kokoro`, `openai`, `google_cloud`,
    /// `elevenlabs`, `azure` or `aws_polly`.
    #[serde(rename = "type")]
    pub provider_type: String,

    /// The engine: for `local`, the local engine (`kokoro`); for
    /// `aws_polly`, Polly's (`neural` unless set, `standard`, `long-form`,
    /// `generative`).
    #[serde(default)]
    pub engine: Option<String>,

    /// Path to Python interpreter (for local providers).
    #[serde(default)]
    pub python_path: Option<String>,

    /// API key (for cloud providers; for `azure`, the Speech resource's
    /// key).
    #[serde(default)]
    pub api_key: Option<String>,

    /// Model name (for OpenAI, ElevenLabs).
    #[serde(default)]
    pub model: Option<String>,

    /// The vendor's region (for `azure` and `aws_polly`).
    #[serde(default)]
    pub region: Option<String>,

    /// AWS credentials (for `aws_polly`); both or neither. Unset, the
    /// environment's or the machine's role are used.
    #[serde(default)]
    pub access_key_id: Option<String>,
    #[serde(default)]
    pub secret_access_key: Option<String>,

    /// Another endpoint than the vendor's (for `elevenlabs`, `azure`,
    /// `aws_polly`): a proxy, or a stand-in in tests.
    #[serde(default)]
    pub endpoint: Option<String>,

    /// GPU device for local models: "auto", "cuda", "cuda:0", "cuda:1", "cpu".
    #[serde(default = "default_device")]
    pub device: String,

    /// The engine's binary (for `piper`); `piper` on the PATH when unset.
    #[serde(default)]
    pub binary: Option<String>,

    /// Where the voices are (for `piper`): `<voice>.onnx` and its `.json`.
    #[serde(default)]
    pub voices_dir: Option<String>,

    /// The voice spoken when a request names none (for `piper`):
    /// `en_US-ljspeech-medium` unless set.
    #[serde(default)]
    pub voice: Option<String>,
}

fn default_device() -> String {
    "auto".to_string()
}

// ---------------------------------------------------------------------------
// STT
// ---------------------------------------------------------------------------

/// Speech recognition: named providers, each an
/// [`fcp_media::stt::SttProviderConfig`] —
/// `[stt.providers.deepgram] type = "deepgram"` and so on.
#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SttSection {
    /// The recognizer (a key of `providers`) a request naming none is sent to,
    /// when the tenant has chosen none of its own. Needed when there are
    /// several; with one, that one.
    #[setting(service, live = "requests")]
    #[serde(default)]
    pub default_provider: Option<String>,

    /// The language (BCP 47) a request naming none is heard in.
    #[setting(service, live = "requests")]
    #[serde(default = "default_language")]
    pub language: String,

    /// The platform's recognizers, by name: `[stt.providers.<name>]` with a
    /// `type` (`deepgram`, `openai`, `local`, `remote`) and that type's keys.
    #[setting(
        content = "platform rows of `speech_accounts`, keys sealed, at Speech › Platform providers (C9e)"
    )]
    #[serde(default)]
    pub providers: std::collections::BTreeMap<String, fcp_media::stt::SttProviderConfig>,
}

/// Written out, not derived: a file with no `[stt]` at all takes this,
/// and a derived one would leave the language empty, which a provider
/// told the language (Deepgram) refuses.
impl Default for SttSection {
    fn default() -> Self {
        Self {
            default_provider: None,
            language: default_language(),
            providers: Default::default(),
        }
    }
}

impl SttSection {
    /// The default provider's name, when any provider is configured.
    pub fn default_name(&self) -> Option<&str> {
        self.default_provider
            .as_deref()
            .or_else(|| self.providers.keys().next().map(String::as_str))
    }
}

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoggingSection {
    /// Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter.
    #[setting(bootstrap)]
    #[serde(default = "default_log_level")]
    pub level: String,
    /// Log format: `json`, `pretty` or `compact`.
    #[setting(bootstrap)]
    #[serde(default = "default_log_format")]
    pub format: String,
}

fn default_log_level() -> String {
    "info".to_string()
}
fn default_log_format() -> String {
    "pretty".to_string()
}

impl Default for LoggingSection {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: default_log_format(),
        }
    }
}

// ---------------------------------------------------------------------------
// Cluster
// ---------------------------------------------------------------------------

#[crate::section]
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// Join cluster membership through `redis_url`, so the admin and peers see
    /// this node. Off by default; the service beacon is written either way.
    #[setting(service, live)]
    #[serde(default)]
    pub enabled: bool,

    /// Deployment region this node advertises in cluster membership, e.g.
    /// `us-east`; falls back to the `FCP_REGION` environment variable.
    /// Placement prefers nodes in the caller's region. See
    /// `docs/MULTI_REGION.md`.
    #[setting(node, live)]
    #[serde(default)]
    pub region: Option<String>,
    /// The Redis membership heartbeats into, and the service beacon
    /// (`docs/SERVICES.md`) whether or not this node is a member.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default = "default_redis_url")]
    pub redis_url: String,
    /// Seconds between this node's membership heartbeats. Default: 5.
    #[setting(service, live)]
    #[serde(default = "default_heartbeat_interval")]
    pub heartbeat_interval_secs: u64,
    /// Seconds a heartbeat stays valid: a node silent for longer is taken to be
    /// gone. Default: 15; keep it a few heartbeats long.
    #[setting(service, live)]
    #[serde(default = "default_heartbeat_ttl")]
    pub heartbeat_ttl_secs: u64,
}

fn default_redis_url() -> String {
    "redis://localhost:6379".to_string()
}
fn default_heartbeat_interval() -> u64 {
    5
}
fn default_heartbeat_ttl() -> u64 {
    15
}

impl Default for ClusterSection {
    fn default() -> Self {
        Self {
            enabled: false,
            region: None,
            redis_url: default_redis_url(),
            heartbeat_interval_secs: default_heartbeat_interval(),
            heartbeat_ttl_secs: default_heartbeat_ttl(),
        }
    }
}

// ---------------------------------------------------------------------------
// Loader
// ---------------------------------------------------------------------------

/// Load configuration from a TOML file, falling back to defaults.
pub fn load_config(path: Option<&str>) -> anyhow::Result<TtsServerConfig> {
    match path {
        Some(p) => {
            let text = std::fs::read_to_string(p)
                .map_err(|e| anyhow::anyhow!("Failed to read config '{}': {}", p, e))?;
            let config: TtsServerConfig = crate::parse_file("tts", &text)
                .map_err(|e| e.context(format!("Failed to parse config '{}'", p)))?;
            Ok(config)
        }
        None => Ok(TtsServerConfig {
            service: ServiceSection::default(),
            http: HttpSection::default(),
            auth: AuthSection::default(),
            tts: TtsSection::default(),
            stt: SttSection::default(),
            logging: LoggingSection::default(),
            cluster: ClusterSection::default(),
            storage: StorageSection::default(),
            settings: Default::default(),
            snmp_agent: Default::default(),
        }),
    }
}

pub fn validate_runtime_config(config: &TtsServerConfig) -> anyhow::Result<()> {
    if config.auth.tokens.is_empty() && !config.auth.allow_unauthenticated {
        anyhow::bail!(
            "Authentication is required by default. Configure [auth].tokens or set [auth].allow_unauthenticated = true explicitly"
        );
    }
    validate_node_file(config)
}

/// A node's own file as its first-start import is checked
/// (`Service::with_node_file_check`, `docs/CONFIGURATION_IN_DATABASE.md`
/// C8): [`validate_runtime_config`] without "`[auth] tokens` are needed",
/// tokens the node commonly pins (`FCP_TTS_AUTH_TOKENS`) and the store
/// never sees. The node holds itself to the whole rule with its pins at
/// every start and in `--check-config`; a change made at the admin is
/// still held to it.
pub fn validate_node_file(config: &TtsServerConfig) -> anyhow::Result<()> {
    // That there is a provider at all is not this check's to say: the
    // platform's providers may be stored (C9e), and a moved one is no longer
    // here. The server refuses to start with none, stored or the file's.
    if config.stt.providers.len() > 1 && config.stt.default_provider.is_none() {
        anyhow::bail!("[stt] default_provider must name one of the [stt.providers]");
    }
    // Named among the file's recognizers while it has them; once they have
    // moved, the server checks the name against those it makes.
    if let Some(name) = &config.stt.default_provider {
        if !config.stt.providers.is_empty() && !config.stt.providers.contains_key(name) {
            anyhow::bail!("[stt] default_provider = \"{name}\" is not one of the [stt.providers]");
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> TtsServerConfig {
        TtsServerConfig {
            settings: Default::default(),
            snmp_agent: Default::default(),
            service: ServiceSection::default(),
            http: HttpSection::default(),
            auth: AuthSection::default(),
            tts: TtsSection {
                default_provider: "primary".to_string(),
                cache_dir: "/tmp/fcp/tts-test".into(),
                cache_max_size_mb: 100,
                default_language: "en-US".to_string(),
                default_voice: None,
                providers: vec![ProviderEntry {
                    name: "primary".to_string(),
                    provider_type: "openai".to_string(),
                    engine: None,
                    python_path: None,
                    api_key: Some("test-key".to_string()),
                    model: Some("tts-1".to_string()),
                    device: "auto".to_string(),
                    binary: None,
                    voices_dir: None,
                    voice: None,
                    region: None,
                    access_key_id: None,
                    secret_access_key: None,
                    endpoint: None,
                }],
            },
            stt: SttSection::default(),
            logging: LoggingSection::default(),
            cluster: ClusterSection::default(),
            storage: StorageSection::default(),
        }
    }

    #[test]
    fn test_default_bind_is_loopback() {
        assert_eq!(default_http_bind(), "127.0.0.1:8093");
    }

    #[test]
    fn test_validate_runtime_config_requires_explicit_auth_opt_out() {
        let config = test_config();
        let error = validate_runtime_config(&config).unwrap_err();
        assert!(error
            .to_string()
            .contains("Authentication is required by default"));
    }

    #[test]
    fn test_validate_runtime_config_allows_explicit_unauthenticated_mode() {
        let mut config = test_config();
        config.auth.allow_unauthenticated = true;

        validate_runtime_config(&config).unwrap();
    }

    #[test]
    fn speech_providers_are_named_and_the_default_must_be_one_of_them() {
        let mut config: TtsServerConfig = fcp_core::config::parse_toml(
            r#"[auth]
tokens = ["t"]

[stt]
language = "en-GB"

[stt.providers.deepgram]
type = "deepgram"
api_key = "dg"

[stt.providers.whisper]
type = "local"
model = "small"
"#,
        )
        .unwrap();
        assert!(config.tts.providers.is_empty());
        let error = validate_runtime_config(&config).unwrap_err().to_string();
        assert!(error.contains("default_provider must name"), "{error}");
        config.stt.default_provider = Some("whisper".into());
        validate_runtime_config(&config).unwrap();
        assert_eq!(config.stt.default_name(), Some("whisper"));
        config.stt.default_provider = Some("nope".into());
        assert!(validate_runtime_config(&config).is_err());
        assert!(fcp_core::config::parse_toml::<TtsServerConfig>(
            "[stt.providers.x]\ntype = \"deepgram\"\napi_key = \"k\"\nvoice = \"v\"\n"
        )
        .is_err());
    }

    /// A file with no `[stt]` is heard in the default language, as one with
    /// an empty `[stt]` is: D8 sent Deepgram an empty language.
    #[test]
    fn no_stt_section_is_heard_in_the_default_language() {
        let none: TtsServerConfig =
            fcp_core::config::parse_toml("[auth]\ntokens = [\"t\"]\n").unwrap();
        let empty: TtsServerConfig =
            fcp_core::config::parse_toml("[auth]\ntokens = [\"t\"]\n[stt]\n").unwrap();
        assert_eq!(none.stt.language, "en-US");
        assert_eq!(empty.stt.language, none.stt.language);
        assert_eq!(SttSection::default().language, "en-US");
    }
}
