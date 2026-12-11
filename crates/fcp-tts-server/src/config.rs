//! The configuration, declared in `fcp-settings` with every setting's marks
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.1, `docs/SETTINGS.md`).

pub use fcp_settings::tts::*;

use fcp_core::speech::{PlatformSpeechProvider, SpeechPurpose};
use std::collections::{BTreeMap, BTreeSet};

/// The providers this server makes: the platform's stored ones
/// (`docs/CONFIGURATION_IN_DATABASE.md` C9e) and the file's no stored one of
/// its purpose names; with the recognizers' names that came from the store.
/// A stored row that does not read is left out, said in the log.
pub fn with_stored(
    config: &TtsServerConfig,
    stored: &[PlatformSpeechProvider],
) -> (
    Vec<ProviderEntry>,
    BTreeMap<String, fcp_media::stt::SttProviderConfig>,
    BTreeSet<String>,
) {
    let mut tts = Vec::new();
    let mut stt = BTreeMap::new();
    let mut stored_stt = BTreeSet::new();
    for p in stored {
        let mut entry = p.entry.clone();
        match p.purpose {
            SpeechPurpose::Tts => {
                entry.insert("name".into(), serde_json::Value::String(p.name.clone()));
                match serde_json::from_value::<ProviderEntry>(serde_json::Value::Object(entry)) {
                    Ok(e) => tts.push(e),
                    Err(e) => {
                        tracing::warn!(provider = %p.name, error = %e, "A stored TTS provider does not read — skipping")
                    }
                }
            }
            SpeechPurpose::Stt => {
                match serde_json::from_value::<fcp_media::stt::SttProviderConfig>(
                    serde_json::Value::Object(entry),
                ) {
                    Ok(c) => {
                        stt.insert(p.name.clone(), c);
                        stored_stt.insert(p.name.clone());
                    }
                    Err(e) => {
                        tracing::warn!(provider = %p.name, error = %e, "A stored speech provider does not read — skipping")
                    }
                }
            }
        }
    }
    let all_stored_tts: BTreeSet<&str> = stored
        .iter()
        .filter(|p| p.purpose == SpeechPurpose::Tts)
        .map(|p| p.name.as_str())
        .collect();
    for e in &config.tts.providers {
        if !all_stored_tts.contains(e.name.as_str()) {
            tts.push(e.clone());
        }
    }
    let all_stored_stt: BTreeSet<&str> = stored
        .iter()
        .filter(|p| p.purpose == SpeechPurpose::Stt)
        .map(|p| p.name.as_str())
        .collect();
    for (name, c) in &config.stt.providers {
        if !all_stored_stt.contains(name.as_str()) {
            stt.insert(name.clone(), c.clone());
        }
    }
    (tts, stt, stored_stt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_providers_stand_over_the_files_of_their_name() {
        let config: TtsServerConfig = toml::from_str(
            r#"
            [[tts.providers]]
            name = "piper"
            type = "piper"
            [[tts.providers]]
            name = "openai"
            type = "openai"
            api_key = "file-key"
            [stt.providers.deepgram]
            type = "deepgram"
            api_key = "file-dg"
            "#,
        )
        .unwrap();
        let entry = |v: serde_json::Value| v.as_object().unwrap().clone();
        let stored = vec![
            PlatformSpeechProvider::new(
                SpeechPurpose::Tts,
                "openai".into(),
                entry(serde_json::json!({"type": "openai", "api_key": "stored-key"})),
            ),
            PlatformSpeechProvider::new(
                SpeechPurpose::Stt,
                "deepgram".into(),
                entry(serde_json::json!({"type": "deepgram", "api_key": "stored-dg"})),
            ),
        ];
        let (tts, stt, stored_stt) = with_stored(&config, &stored);
        let names: Vec<&str> = tts.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["openai", "piper"]);
        assert_eq!(tts[0].api_key.as_deref(), Some("stored-key"));
        match &stt["deepgram"] {
            fcp_media::stt::SttProviderConfig::Deepgram { api_key, .. } => {
                assert_eq!(api_key, "stored-dg")
            }
            other => panic!("{other:?}"),
        }
        assert!(stored_stt.contains("deepgram"));
        let (tts, stt, _) = with_stored(&config, &[]);
        assert_eq!((tts.len(), stt.len()), (2, 1));
    }
}
