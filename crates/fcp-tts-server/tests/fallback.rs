//! A tenant's chosen provider down at the moment it is asked to speak
//! (`docs/DEEP_TESTING_2.md` D5, `docs/TENANT_SPEECH.md` S3): the server's
//! default speaks, so a call is never silent; a request that names the
//! provider is told it failed. Skipped without `FCP_TEST_DATABASE_URL`.

use fcp_core::speech::{SpeechSettingsStore, TenantSpeech};
use fcp_media::stt::wav_bytes;
use fcp_testkit::service::Service;
use fcp_testkit::smoke::{self, free_port};
use fcp_testkit::stt::ScriptedStt;
use fcp_testkit::tts::{StandInTts, TONE_HZ};
use fcp_testkit::{Seed, TestDatabase};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-tts");

async fn synthesize(base: &str, body: serde_json::Value) -> (u16, Vec<u8>) {
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/synthesize"))
        .bearer_auth("tts-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.bytes().await.unwrap().to_vec())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tenants_provider_down_gives_way_to_the_default() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let seed = Seed::new(db.url(), "e2e.local").await;
    let eleven = StandInTts::elevenlabs("eleven-key").await;
    // Azure's address answers nothing: the provider is down.
    let dead = format!("http://127.0.0.1:{}", free_port());
    let http = free_port();
    let cache = tempfile::tempdir().unwrap();
    let config = format!(
        r#"[http]
bind_address = "127.0.0.1:{http}"

[auth]
tokens = ["tts-token"]

[storage]
database_url = "{db}"

[tts]
default_provider = "eleven"
cache_dir = "{cache}"

[[tts.providers]]
name = "eleven"
type = "elevenlabs"
api_key = "eleven-key"
endpoint = "{eleven}"

[[tts.providers]]
name = "azure"
type = "azure"
api_key = "azure-key"
region = "westeurope"
endpoint = "{dead}"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        cache = smoke::toml_path(cache.path()),
        eleven = eleven.url(),
    );
    let server = Service::start(
        "tts",
        BIN,
        &config,
        &format!("http://127.0.0.1:{http}/health"),
    )
    .await;
    let base = format!("http://127.0.0.1:{http}");
    let tenant = seed.tenant_id;
    seed.storage()
        .put_tenant_speech(&TenantSpeech {
            tenant_id: tenant,
            provider: Some("azure".into()),
            voice: Some("en-US-JennyNeural".into()),
            language: Some("en-US".into()),
            voices: Default::default(),
            recognizer: None,
            recognition_language: None,
            updated_at: std::time::SystemTime::now(),
        })
        .await
        .unwrap();

    // The tenant's choice cannot speak: the default does.
    let (code, bytes) = synthesize(
        &base,
        serde_json::json!({"text": "Welcome to Acme", "tenant_id": tenant.to_string()}),
    )
    .await;
    if code != 200 {
        let logs = server.kill().await;
        panic!(
            "a call's prompt with the tenant's provider down: {code} {}\n{logs}",
            String::from_utf8_lossy(&bytes)
        );
    }
    let reader = hound::WavReader::new(std::io::Cursor::new(bytes)).unwrap();
    let samples: Vec<i16> = reader.into_samples().map(Result::unwrap).collect();
    assert!(
        fcp_testkit::wav::contains_tone(&samples, TONE_HZ as u32),
        "the default's audio"
    );
    assert!(
        !eleven.requests().is_empty(),
        "the default was asked to speak"
    );

    // A request naming the provider is told.
    let (code, _) = synthesize(
        &base,
        serde_json::json!({"text": "Welcome", "tenant_id": tenant.to_string(), "provider": "azure"}),
    )
    .await;
    assert!(code >= 500, "a named provider that is down answered {code}");
    server.stop().await;
    db.drop_db().await;
}

/// The same for recognition: a tenant whose recognizer is down is heard by
/// the default, and a request naming it is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tenants_recognizer_down_gives_way_to_the_default() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let seed = Seed::new(db.url(), "e2e.local").await;
    let scripted = ScriptedStt::start("upstream", &[(700, "sales")]).await;
    let dead = format!("http://127.0.0.1:{}", free_port());
    let http = free_port();
    let config = format!(
        r#"[http]
bind_address = "127.0.0.1:{http}"

[auth]
tokens = ["tts-token"]

[storage]
database_url = "{db}"

[stt]
default_provider = "scripted"

[stt.providers.scripted]
type = "remote"
url = "{url}"
auth_token = "upstream"

[stt.providers.down]
type = "remote"
url = "{dead}"
auth_token = "upstream"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        url = scripted.url(),
    );
    let server = Service::start(
        "tts",
        BIN,
        &config,
        &format!("http://127.0.0.1:{http}/health"),
    )
    .await;
    let tenant = seed.tenant_id;
    seed.storage()
        .put_tenant_speech(&TenantSpeech {
            tenant_id: tenant,
            provider: None,
            voice: None,
            language: Some("en-US".into()),
            voices: Default::default(),
            recognizer: Some("down".into()),
            recognition_language: None,
            updated_at: std::time::SystemTime::now(),
        })
        .await
        .unwrap();
    let tone: Vec<i16> = (0..16 * 900)
        .map(|i| (9000.0 * (2.0 * std::f64::consts::PI * 700.0 * i as f64 / 16_000.0).sin()) as i16)
        .collect();
    let post = |query: String| {
        let body = wav_bytes(&tone);
        async move {
            let r = reqwest::Client::new()
                .post(format!("http://127.0.0.1:{http}/v1/transcribe?{query}"))
                .bearer_auth("tts-token")
                .header("Content-Type", "audio/wav")
                .body(body)
                .send()
                .await
                .unwrap();
            (r.status().as_u16(), r.text().await.unwrap_or_default())
        }
    };
    let (code, body) = post(format!("tenant_id={tenant}")).await;
    if code != 200 {
        let logs = server.kill().await;
        panic!("a Gather with the tenant's recognizer down: {code} {body}\n{logs}");
    }
    let heard: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(heard["text"], "sales", "{body}");
    let (code, _) = post(format!("tenant_id={tenant}&provider=down")).await;
    assert!(
        code >= 500,
        "a named recognizer that is down answered {code}"
    );
    server.stop().await;
    db.drop_db().await;
}
