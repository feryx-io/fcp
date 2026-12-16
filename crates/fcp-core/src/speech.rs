//! A tenant's speech settings (`docs/TENANT_SPEECH.md`, phase S2): what the
//! TTS server speaks a tenant's words with when the request names nothing.

use crate::TenantId;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::SystemTime;

/// What a tenant's speech sounds like, where a request does not say.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TenantSpeech {
    pub tenant_id: TenantId,
    /// One of the TTS server's providers, by name; unset is its default.
    #[serde(default)]
    pub provider: Option<String>,
    /// The voice when no language below names one; unset is the provider's.
    #[serde(default)]
    pub voice: Option<String>,
    /// The language a request without one is spoken in (`en-US`).
    #[serde(default)]
    pub language: Option<String>,
    /// A voice per language (`es-ES` → `es_ES-davefx-medium`), over `voice`.
    #[serde(default)]
    pub voices: BTreeMap<String, String>,
    /// What hears the tenant (`docs/TENANT_RECOGNITION.md`): one of the
    /// server's recognizers, or an account of the tenant's that hears;
    /// unset is the server's default.
    #[serde(default)]
    pub recognizer: Option<String>,
    /// The language the tenant is heard in when a request names none;
    /// unset is `language`.
    #[serde(default)]
    pub recognition_language: Option<String>,
    pub updated_at: SystemTime,
}

impl TenantSpeech {
    /// Nothing chosen: the platform's defaults.
    pub fn defaults(tenant_id: TenantId) -> Self {
        Self {
            tenant_id,
            provider: None,
            voice: None,
            language: None,
            voices: BTreeMap::new(),
            recognizer: None,
            recognition_language: None,
            updated_at: SystemTime::now(),
        }
    }

    /// The language the tenant is heard in: its own for hearing, else the
    /// one its words are spoken in.
    pub fn heard_language(&self) -> Option<&str> {
        self.recognition_language
            .as_deref()
            .or(self.language.as_deref())
            .filter(|l| !l.trim().is_empty())
    }

    /// The voice for `language`: its own, else the tenant's voice.
    pub fn voice_for(&self, language: &str) -> Option<&str> {
        self.voices
            .get(language)
            .or_else(|| {
                // `es` names every Spanish.
                let base = language.split(['-', '_']).next().unwrap_or(language);
                self.voices.get(base)
            })
            .map(String::as_str)
            .or(self.voice.as_deref())
    }
}

/// Where tenants' speech settings are kept.
#[async_trait]
pub trait SpeechSettingsStore: Send + Sync {
    async fn get_tenant_speech(&self, tenant_id: &TenantId)
        -> anyhow::Result<Option<TenantSpeech>>;
    async fn put_tenant_speech(&self, speech: &TenantSpeech) -> anyhow::Result<()>;
    /// Whether there were any.
    async fn delete_tenant_speech(&self, tenant_id: &TenantId) -> anyhow::Result<bool>;

    /// The platform's providers held back from tenants
    /// (`docs/TENANT_SPEECH.md` S3): all are offered unless named here.
    async fn held_back_providers(&self) -> anyhow::Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// What the platform charges per million characters for each of its
    /// providers (`docs/SPEECH_CAPS.md` §2): an estimated cost, not a cap.
    async fn speech_prices(&self) -> anyhow::Result<BTreeMap<String, f64>> {
        Ok(BTreeMap::new())
    }

    async fn put_speech_prices(&self, _prices: &BTreeMap<String, f64>) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no speech prices")
    }

    /// What the platform charges per minute heard by each of its
    /// recognizers (`docs/TENANT_RECOGNITION.md` R3).
    async fn speech_minute_prices(&self) -> anyhow::Result<BTreeMap<String, f64>> {
        Ok(BTreeMap::new())
    }

    async fn put_speech_minute_prices(
        &self,
        _prices: &BTreeMap<String, f64>,
    ) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no speech prices")
    }

    async fn put_held_back_providers(&self, _providers: &[String]) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no platform speech settings")
    }
}

/// A tenant's own account with a TTS vendor (bring your own key,
/// `docs/TENANT_SPEECH.md` S3): its voices are the tenant's alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechAccount {
    pub id: uuid::Uuid,
    pub tenant_id: TenantId,
    /// The tenant's name for it, unique in the tenant.
    pub name: String,
    pub kind: SpeechAccountKind,
    /// AWS and Azure: where the account is.
    #[serde(default)]
    pub region: Option<String>,
    /// OpenAI's model (`tts-1`), ElevenLabs' (`eleven_multilingual_v2`).
    #[serde(default)]
    pub model: Option<String>,
    /// Another endpoint for the vendor (a regional or proxied one).
    #[serde(default)]
    pub endpoint: Option<String>,
    /// AWS: the access key id; the secret below is the secret access key.
    #[serde(default)]
    pub access_key_id: Option<String>,
    /// The API key, subscription key or secret access key: sealed at rest,
    /// written and never read back by the API.
    #[serde(default)]
    pub secret: Option<String>,
    /// What the vendor charges per million characters, for an estimated
    /// cost beside the usage (`docs/SPEECH_CAPS.md` §2); in the tenant's
    /// own currency.
    #[serde(default)]
    pub price_per_million: Option<f64>,
    /// What the vendor charges per minute heard (`docs/TENANT_RECOGNITION.md`
    /// R3), for an estimated cost.
    #[serde(default)]
    pub price_per_minute: Option<f64>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

/// The vendors a tenant may bring an account with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum SpeechAccountKind {
    Openai,
    Elevenlabs,
    Azure,
    AwsPolly,
    GoogleCloud,
    /// Recognition only.
    Deepgram,
}

impl SpeechAccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Elevenlabs => "elevenlabs",
            Self::Azure => "azure",
            Self::AwsPolly => "aws_polly",
            Self::GoogleCloud => "google_cloud",
            Self::Deepgram => "deepgram",
        }
    }

    /// Whether an account of this kind can speak (a voice provider).
    pub fn speaks(self) -> bool {
        !matches!(self, Self::Deepgram)
    }

    /// Whether it can hear (a recognizer), with what FCP has
    /// (`docs/TENANT_RECOGNITION.md` Q4): OpenAI and Deepgram.
    pub fn hears(self) -> bool {
        matches!(self, Self::Openai | Self::Deepgram)
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Openai,
            Self::Elevenlabs,
            Self::Azure,
            Self::AwsPolly,
            Self::GoogleCloud,
            Self::Deepgram,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }

    /// Whether `region` is required.
    pub fn needs_region(self) -> bool {
        matches!(self, Self::Azure | Self::AwsPolly)
    }
}

/// How a tenant's settings or a request name one of its accounts as the
/// provider: `account:<id>`.
pub const ACCOUNT_PREFIX: &str = "account:";

/// The account a provider name points at, if it names one.
pub fn account_of(provider: &str) -> Option<uuid::Uuid> {
    provider.strip_prefix(ACCOUNT_PREFIX)?.parse().ok()
}

/// Where tenants' own speech accounts are kept, their secrets sealed.
#[async_trait]
pub trait SpeechAccountStore: Send + Sync {
    async fn list_speech_accounts(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Vec<SpeechAccount>>;
    async fn get_speech_account(
        &self,
        tenant_id: &TenantId,
        id: &uuid::Uuid,
    ) -> anyhow::Result<Option<SpeechAccount>>;
    async fn put_speech_account(&self, account: &SpeechAccount) -> anyhow::Result<()>;
    /// Whether there was one.
    async fn delete_speech_account(
        &self,
        tenant_id: &TenantId,
        id: &uuid::Uuid,
    ) -> anyhow::Result<bool>;

    /// The platform's providers (C9e), their secrets opened: by purpose,
    /// then name.
    async fn list_platform_speech_providers(&self) -> anyhow::Result<Vec<PlatformSpeechProvider>> {
        Ok(Vec::new())
    }

    async fn get_platform_speech_provider(
        &self,
        id: &uuid::Uuid,
    ) -> anyhow::Result<Option<PlatformSpeechProvider>> {
        let _ = id;
        Ok(None)
    }

    /// Create or replace by id, its secrets sealed.
    async fn put_platform_speech_provider(
        &self,
        provider: &PlatformSpeechProvider,
    ) -> anyhow::Result<()> {
        let _ = provider;
        Err(anyhow::anyhow!(
            "this store keeps no platform speech providers"
        ))
    }

    /// Whether there was one.
    async fn delete_platform_speech_provider(&self, id: &uuid::Uuid) -> anyhow::Result<bool> {
        let _ = id;
        Err(anyhow::anyhow!(
            "this store keeps no platform speech providers"
        ))
    }
}

/// What a platform provider does: speak (`[[tts.providers]]`) or hear
/// (`[stt.providers.<name>]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum SpeechPurpose {
    Tts,
    Stt,
}

impl SpeechPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tts => "tts",
            Self::Stt => "stt",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tts" => Some(Self::Tts),
            "stt" => Some(Self::Stt),
            _ => None,
        }
    }
}

/// The fields of a platform provider's entry that are secrets: sealed in
/// the row apart from the rest, never shown.
pub const PLATFORM_SECRET_FIELDS: &[&str] = &["api_key", "secret_access_key", "auth_token"];

/// One of the platform's speech providers, kept as a row of
/// `speech_accounts` without a tenant (`docs/CONFIGURATION_IN_DATABASE.md`
/// C9e): the shape it had in the TTS server's file. `entry` is the file's
/// table for it — `[[tts.providers]]`'s fields without `name`, or
/// `[stt.providers.<name>]`'s — with its `type`; its secrets (the
/// [`PLATFORM_SECRET_FIELDS`] it has) are in it as the store hands it out,
/// sealed apart at rest.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PlatformSpeechProvider {
    pub id: uuid::Uuid,
    pub purpose: SpeechPurpose,
    /// How requests and tenants name it, unique within its purpose.
    pub name: String,
    pub entry: serde_json::Map<String, serde_json::Value>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl std::fmt::Debug for PlatformSpeechProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlatformSpeechProvider")
            .field("id", &self.id)
            .field("purpose", &self.purpose)
            .field("name", &self.name)
            .field("entry", &self.public_entry())
            .finish()
    }
}

impl PlatformSpeechProvider {
    pub fn new(
        purpose: SpeechPurpose,
        name: String,
        entry: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        let now = SystemTime::now();
        Self {
            id: uuid::Uuid::new_v4(),
            purpose,
            name,
            entry,
            created_at: now,
            updated_at: now,
        }
    }

    /// Its `type` (`piper`, `openai`, `deepgram`, …).
    pub fn kind(&self) -> &str {
        self.entry
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("")
    }

    /// The entry without its secrets.
    pub fn public_entry(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut entry = self.entry.clone();
        for field in PLATFORM_SECRET_FIELDS {
            entry.remove(*field);
        }
        entry
    }

    /// The secrets it has set, by field.
    pub fn secrets_set(&self) -> Vec<String> {
        PLATFORM_SECRET_FIELDS
            .iter()
            .filter(|f| {
                self.entry
                    .get(**f)
                    .is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            })
            .map(|f| f.to_string())
            .collect()
    }
}

/// What a tenant's speech cost in one hour with one provider
/// (`docs/TENANT_SPEECH.md` S4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechUsage {
    pub tenant_id: TenantId,
    /// A platform provider's name, or `account:<uuid>`.
    pub provider: String,
    /// The hour's start.
    pub hour: SystemTime,
    pub requests: u64,
    pub characters: u64,
    /// What the provider spoke; the rest came from the cache.
    pub synthesized_characters: u64,
    /// Speech heard, in milliseconds of audio (`docs/TENANT_RECOGNITION.md`
    /// R3); `requests` counts recognitions too.
    #[serde(default)]
    pub recognized_ms: u64,
    /// The site that counted it (`docs/TENANT_SPEECH.md` S5); none for
    /// this deployment's own.
    #[serde(default)]
    pub site_id: Option<String>,
}

/// Where speech usage is counted.
#[async_trait]
pub trait SpeechUsageStore: Send + Sync {
    /// Add these counts to what each hour holds.
    async fn add_speech_usage(&self, usage: &[SpeechUsage]) -> anyhow::Result<()>;
    /// `tenant`'s hours in `[from, to)`, oldest first.
    async fn speech_usage(
        &self,
        tenant_id: &TenantId,
        from: SystemTime,
        to: SystemTime,
    ) -> anyhow::Result<Vec<SpeechUsage>>;

    /// This deployment's own hours changed since `after` (a `ship_seq`),
    /// oldest change first: what a site's link ships up.
    async fn speech_usage_after(
        &self,
        _after: i64,
        _limit: usize,
    ) -> anyhow::Result<Vec<(i64, SpeechUsage)>> {
        Ok(Vec::new())
    }

    /// A site's hours as it counted them, each set rather than added to.
    async fn put_site_speech_usage(
        &self,
        _site_id: &str,
        _usage: &[SpeechUsage],
    ) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no sites' speech usage")
    }

    /// Every cap: the platform's defaults and every tenant's
    /// (`docs/SPEECH_CAPS.md`), for the TTS server to enforce.
    async fn all_speech_caps(&self) -> anyhow::Result<Vec<SpeechCap>> {
        Ok(Vec::new())
    }

    /// The caps on `tenant`, or with `None` the platform's defaults.
    async fn speech_caps(&self, _tenant_id: Option<&TenantId>) -> anyhow::Result<Vec<SpeechCap>> {
        Ok(Vec::new())
    }

    /// Keep a cap, replacing the one of its kind on its tenant and
    /// provider.
    async fn put_speech_cap(&self, _cap: &SpeechCap) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no speech caps")
    }

    /// Remove a cap; whether there was one.
    async fn delete_speech_cap(
        &self,
        _tenant_id: Option<&TenantId>,
        _provider: &str,
        _kind: SpeechCapKind,
        _unit: CapUnit,
    ) -> anyhow::Result<bool> {
        anyhow::bail!("this store keeps no speech caps")
    }

    /// The warnings said and not yet cleared: tenant, provider, unit and
    /// the month (its first day) each was for.
    async fn open_speech_cap_notices(
        &self,
    ) -> anyhow::Result<Vec<(TenantId, String, CapUnit, SystemTime)>> {
        Ok(Vec::new())
    }

    /// Mark every warning for `tenant`'s cap on `provider` in `month`
    /// cleared; whether any was open.
    async fn clear_speech_cap_notices(
        &self,
        _tenant_id: &TenantId,
        _provider: &str,
        _unit: CapUnit,
        _month: SystemTime,
    ) -> anyhow::Result<bool> {
        Ok(false)
    }

    /// Note that `tenant` passed `level` of its cap on `provider` in the
    /// month starting `month`; whether this is the first time, or the first
    /// since it was cleared (so the warning is raised once).
    async fn note_speech_cap(
        &self,
        _tenant_id: &TenantId,
        _provider: &str,
        _unit: CapUnit,
        _month: SystemTime,
        _level: CapLevel,
        _cap: u64,
        _used: u64,
    ) -> anyhow::Result<bool> {
        Ok(false)
    }

    /// Every tenant's use per provider and source (a site's id, '' for
    /// this deployment's own) since `from`, in `unit`'s base (characters,
    /// or milliseconds heard).
    async fn used_by_source(
        &self,
        _from: SystemTime,
        _unit: CapUnit,
    ) -> anyhow::Result<Vec<(TenantId, String, String, u64)>> {
        Ok(Vec::new())
    }

    /// Keep the cloud's view of a cap for a tenant's sites (`docs/SPEECH_CAPS.md`
    /// §5), written only when it changed so the journal carries changes.
    async fn put_site_speech_cap(&self, _cap: &SiteSpeechCap) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no sites' speech caps")
    }

    /// A tenant's caps as its sites are told them.
    async fn site_speech_caps(&self, _tenant_id: &TenantId) -> anyhow::Result<Vec<SiteSpeechCap>> {
        Ok(Vec::new())
    }

    async fn delete_site_speech_cap(
        &self,
        _tenant_id: &TenantId,
        _provider: &str,
        _unit: CapUnit,
    ) -> anyhow::Result<bool> {
        Ok(false)
    }

    /// At a site: the cloud's cap on `tenant` speaking with `provider`, and
    /// what was synthesized this month everywhere but here.
    async fn put_carried_speech_cap(
        &self,
        _tenant_id: &TenantId,
        _provider: &str,
        _unit: CapUnit,
        _month: SystemTime,
        _cap: u64,
        _used_elsewhere: u64,
    ) -> anyhow::Result<()> {
        anyhow::bail!("this store keeps no carried speech caps")
    }

    async fn delete_carried_speech_cap(
        &self,
        _tenant_id: &TenantId,
        _provider: &str,
        _unit: CapUnit,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// Every tenant's use per provider and unit since `from` (the month's
    /// start), in the unit's base (characters synthesized, milliseconds
    /// heard), this deployment's and its sites' together; at a site, with
    /// what the cloud says was used elsewhere.
    async fn used_since(
        &self,
        _from: SystemTime,
    ) -> anyhow::Result<Vec<(TenantId, String, CapUnit, u64)>> {
        Ok(Vec::new())
    }
}

/// A cap as the cloud tells a tenant's sites (`docs/SPEECH_CAPS.md` §5): the
/// cap that applies, and the month's synthesized characters by where they
/// were spoken ('' the cloud, else a site's id), so each site can leave out
/// its own, which it counts itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteSpeechCap {
    pub tenant_id: TenantId,
    pub provider: String,
    /// What the cap counts; `used` is in its base.
    #[serde(default)]
    pub unit: CapUnit,
    /// The month's start (UTC).
    pub month: SystemTime,
    pub cap: u64,
    #[serde(default)]
    pub used: BTreeMap<String, u64>,
}

impl SiteSpeechCap {
    /// The journal's id for it: unique across tenants.
    pub fn row_id(&self) -> String {
        Self::row_id_of(&self.tenant_id, &self.provider, self.unit)
    }

    /// `<tenant>/<provider>` for characters, `…@minutes` for minutes (a
    /// provider's name has no `@`).
    pub fn row_id_of(tenant_id: &TenantId, provider: &str, unit: CapUnit) -> String {
        match unit {
            CapUnit::Characters => format!("{tenant_id}/{provider}"),
            CapUnit::Minutes => format!("{tenant_id}/{provider}@minutes"),
        }
    }

    /// The provider and unit a row id names.
    pub fn provider_of(row_id: &str) -> Option<(&str, CapUnit)> {
        let (_, rest) = row_id.split_once('/')?;
        Some(match rest.strip_suffix("@minutes") {
            Some(p) => (p, CapUnit::Minutes),
            None => (rest, CapUnit::Characters),
        })
    }

    /// What was spoken everywhere but at `site`.
    pub fn used_elsewhere(&self, site: &str) -> u64 {
        self.used
            .iter()
            .filter(|(source, _)| source.as_str() != site)
            .map(|(_, n)| *n)
            .sum()
    }
}

/// What a cap counts (`docs/TENANT_RECOGNITION.md` R3): characters a
/// provider synthesized, or minutes a recognizer heard (counted in
/// milliseconds).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum CapUnit {
    #[default]
    Characters,
    Minutes,
}

impl CapUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Characters => "characters",
            Self::Minutes => "minutes",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "characters" => Some(Self::Characters),
            "minutes" => Some(Self::Minutes),
            _ => None,
        }
    }

    /// A cap of `n` in its base: characters, or milliseconds.
    pub fn base(self, n: u64) -> u64 {
        match self {
            Self::Characters => n,
            Self::Minutes => n.saturating_mul(60_000),
        }
    }
}

/// How far into its cap a tenant is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapLevel {
    Ok,
    /// 80 % or more.
    Near,
    Reached,
}

impl CapLevel {
    /// Where `used` of `cap` stands.
    pub fn of(used: u64, cap: u64) -> Self {
        if used >= cap {
            Self::Reached
        } else if used.saturating_mul(5) >= cap.saturating_mul(4) {
            Self::Near
        } else {
            Self::Ok
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Near => "near",
            Self::Reached => "reached",
        }
    }
}

/// Who set a cap: the platform, which pays for its providers, or the
/// tenant, which pays for its own accounts (`docs/SPEECH_CAPS.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechCapKind {
    Platform,
    Tenant,
}

impl SpeechCapKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Platform => "platform",
            Self::Tenant => "tenant",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "platform" => Some(Self::Platform),
            "tenant" => Some(Self::Tenant),
            _ => None,
        }
    }
}

/// Synthesized characters a tenant may have spoken with one provider in a
/// calendar month (UTC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechCap {
    /// None: the platform's default for every tenant.
    pub tenant_id: Option<TenantId>,
    /// A platform provider's name, or `account:<uuid>`.
    pub provider: String,
    pub kind: SpeechCapKind,
    /// What it counts; characters unless said.
    #[serde(default)]
    pub unit: CapUnit,
    /// How many of `unit` a month (the name is from before minutes). None
    /// only on a tenant's platform cap: no cap for this tenant, the
    /// platform's default notwithstanding.
    pub monthly_characters: Option<u64>,
}

/// The cap that applies to `tenant` speaking with `provider`: the lowest of
/// the tenant's own and the platform's (the tenant's platform cap, else
/// the platform's default). An account is the tenant's alone to cap.
/// In `unit`, of `unit`'s caps alone.
pub fn effective_cap(
    caps: &[SpeechCap],
    tenant: &TenantId,
    provider: &str,
    unit: CapUnit,
) -> Option<u64> {
    let find = |t: Option<&TenantId>, kind| {
        caps.iter().find(|c| {
            c.tenant_id.as_ref() == t && c.provider == provider && c.kind == kind && c.unit == unit
        })
    };
    let own = find(Some(tenant), SpeechCapKind::Tenant).and_then(|c| c.monthly_characters);
    if account_of(provider).is_some() {
        return own;
    }
    let platform = match find(Some(tenant), SpeechCapKind::Platform) {
        Some(c) => c.monthly_characters,
        None => find(None, SpeechCapKind::Platform).and_then(|c| c.monthly_characters),
    };
    match (own, platform) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// The start of the calendar month (UTC) `at` is in, and of the next.
pub fn month_of(at: SystemTime) -> (SystemTime, SystemTime) {
    use chrono::{Datelike, TimeZone, Utc};
    let t: chrono::DateTime<Utc> = at.into();
    let start = Utc
        .with_ymd_and_hms(t.year(), t.month(), 1, 0, 0, 0)
        .single()
        .unwrap_or(t);
    let (y, m) = if t.month() == 12 {
        (t.year() + 1, 1)
    } else {
        (t.year(), t.month() + 1)
    };
    let next = Utc.with_ymd_and_hms(y, m, 1, 0, 0, 0).single().unwrap_or(t);
    (start.into(), next.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(
        tenant: Option<TenantId>,
        provider: &str,
        kind: SpeechCapKind,
        n: Option<u64>,
    ) -> SpeechCap {
        SpeechCap {
            tenant_id: tenant,
            provider: provider.into(),
            kind,
            unit: CapUnit::Characters,
            monthly_characters: n,
        }
    }

    #[test]
    fn the_lowest_cap_that_applies_is_the_cap() {
        use SpeechCapKind::*;
        let (a, b) = (TenantId::new(), TenantId::new());
        let acct = format!("{ACCOUNT_PREFIX}{}", uuid::Uuid::new_v4());
        let caps = vec![
            cap(None, "openai", Platform, Some(1000)),
            cap(Some(a), "openai", Platform, Some(5000)),
            cap(Some(a), "openai", Tenant, Some(3000)),
            cap(Some(b), "openai", Platform, None),
            cap(None, &acct, Platform, Some(1)),
            cap(Some(a), &acct, Tenant, Some(70)),
        ];
        // The tenant's platform cap overrides the default; its own is lower.
        assert_eq!(
            effective_cap(&caps, &a, "openai", CapUnit::Characters),
            Some(3000)
        );
        // None for this tenant: unlimited, the default notwithstanding.
        assert_eq!(
            effective_cap(&caps, &b, "openai", CapUnit::Characters),
            None
        );
        // Neither: the default.
        assert_eq!(
            effective_cap(&caps, &TenantId::new(), "openai", CapUnit::Characters),
            Some(1000)
        );
        assert_eq!(effective_cap(&caps, &a, "piper", CapUnit::Characters), None);
        // An account answers to its tenant alone.
        assert_eq!(
            effective_cap(&caps, &a, &acct, CapUnit::Characters),
            Some(70)
        );
        assert_eq!(effective_cap(&caps, &b, &acct, CapUnit::Characters), None);
        // A tenant's own cap higher than the platform's changes nothing.
        let caps = vec![
            cap(None, "openai", Platform, Some(1000)),
            cap(Some(a), "openai", Tenant, Some(9000)),
        ];
        assert_eq!(
            effective_cap(&caps, &a, "openai", CapUnit::Characters),
            Some(1000)
        );
    }

    #[test]
    fn a_cap_counts_its_own_unit() {
        let t = TenantId::new();
        let mut minutes = cap(None, "openai", SpeechCapKind::Platform, Some(60));
        minutes.unit = CapUnit::Minutes;
        let caps = vec![
            cap(None, "openai", SpeechCapKind::Platform, Some(1000)),
            minutes,
        ];
        assert_eq!(
            effective_cap(&caps, &t, "openai", CapUnit::Characters),
            Some(1000)
        );
        assert_eq!(
            effective_cap(&caps, &t, "openai", CapUnit::Minutes),
            Some(60)
        );
        assert_eq!(CapUnit::Minutes.base(60), 3_600_000);
        let row = SiteSpeechCap {
            tenant_id: t,
            provider: "openai".into(),
            unit: CapUnit::Minutes,
            month: SystemTime::UNIX_EPOCH,
            cap: 60,
            used: BTreeMap::new(),
        };
        assert_eq!(
            SiteSpeechCap::provider_of(&row.row_id()),
            Some(("openai", CapUnit::Minutes))
        );
        assert_eq!(
            SiteSpeechCap::provider_of(&SiteSpeechCap::row_id_of(
                &t,
                "openai",
                CapUnit::Characters
            )),
            Some(("openai", CapUnit::Characters))
        );
    }

    #[test]
    fn a_month_is_the_calendar_month_in_utc() {
        use chrono::{TimeZone, Utc};
        let at: SystemTime = Utc
            .with_ymd_and_hms(2026, 12, 31, 23, 59, 0)
            .unwrap()
            .into();
        let (start, next) = month_of(at);
        assert_eq!(
            start,
            SystemTime::from(Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap())
        );
        assert_eq!(
            next,
            SystemTime::from(Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap())
        );
    }

    #[test]
    fn a_language_has_its_own_voice_else_the_tenants() {
        let mut s = TenantSpeech::defaults(TenantId::nil());
        assert_eq!(s.voice_for("en-US"), None);
        s.voice = Some("amy".into());
        s.voices.insert("es".into(), "davefx".into());
        s.voices.insert("fr-CA".into(), "lucie".into());
        assert_eq!(s.voice_for("en-US"), Some("amy"));
        assert_eq!(s.voice_for("es-ES"), Some("davefx"));
        assert_eq!(s.voice_for("fr-CA"), Some("lucie"));
        assert_eq!(s.voice_for("fr-FR"), Some("amy"));
    }
}
