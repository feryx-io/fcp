//! Remote TTS provider — delegates synthesis to a shared fcp-tts service via HTTP.
//!
//! When the fcp-tts service is running, other services use this provider instead
//! of spawning their own local TTS subprocess.  This eliminates duplicate model
//! loads and lets the TTS service run on a dedicated GPU node.

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde::Serialize;
use tracing::{debug, warn};

use super::super::{TtsProvider, VoiceInfo};

/// Request body sent to `POST /v1/synthesize` on the fcp-tts service.
#[derive(Serialize)]
struct SynthesizeRequest<'a> {
    text: &'a str,
    /// Unset: the server's choice for the tenant, else its default.
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    voice: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tenant_id: Option<&'a str>,
}

/// TTS provider that calls a remote fcp-tts HTTP service.
pub struct RemoteTtsProvider {
    http: reqwest::Client,
    url: String,
    auth_token: String,
    /// Optional provider name to request on the remote server.
    provider_override: Option<String>,
    /// Tenant ID passed with each request for usage tracking.
    tenant_id: Option<String>,
}

impl RemoteTtsProvider {
    /// POST one synthesis request: the audio, or the status and body it
    /// was refused with.
    async fn post(
        &self,
        url: &str,
        body: &SynthesizeRequest<'_>,
    ) -> Result<std::result::Result<Vec<u8>, (u16, String)>> {
        let response = self
            .http
            .post(url)
            .bearer_auth(&self.auth_token)
            .json(body)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("Remote TTS request failed: {}", e))?;
        let status = response.status();
        if !status.is_success() {
            let error_body = response.text().await.unwrap_or_default();
            return Ok(Err((status.as_u16(), error_body)));
        }
        let bytes = response.bytes().await?;
        debug!(
            bytes = bytes.len(),
            "Received synthesized audio from remote TTS service"
        );
        Ok(Ok(bytes.to_vec()))
    }

    /// Create a new remote TTS provider.
    ///
    /// # Arguments
    /// * `url` — Base URL of the fcp-tts service (e.g. `http://localhost:8093`)
    /// * `auth_token` — Bearer token for authentication
    /// * `provider` — Optional provider name to request (uses server default if None)
    /// * `tenant_id` — Optional tenant ID for usage tracking
    pub fn new(
        url: String,
        auth_token: String,
        provider: Option<String>,
        tenant_id: Option<String>,
    ) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(180))
            .build()?;

        Ok(Self {
            http,
            url: url.trim_end_matches('/').to_string(),
            auth_token,
            provider_override: provider,
            tenant_id,
        })
    }
}

#[async_trait]
impl TtsProvider for RemoteTtsProvider {
    fn name(&self) -> String {
        "remote".to_string()
    }

    async fn synthesize(&self, text: &str, language: &str, voice: Option<&str>) -> Result<Vec<u8>> {
        self.synthesize_for(text, language, voice, None).await
    }

    async fn synthesize_for(
        &self,
        text: &str,
        language: &str,
        voice: Option<&str>,
        tenant: Option<&str>,
    ) -> Result<Vec<u8>> {
        self.synthesize_with(text, language, voice, tenant, None)
            .await
    }

    async fn synthesize_with(
        &self,
        text: &str,
        language: &str,
        voice: Option<&str>,
        tenant: Option<&str>,
        provider: Option<&str>,
    ) -> Result<Vec<u8>> {
        let url = format!("{}/v1/synthesize", self.url);
        let named = provider.or(self.provider_override.as_deref());
        let tenant_id = tenant.or(self.tenant_id.as_deref());
        let body = SynthesizeRequest {
            text,
            language: Some(language).filter(|l| !l.is_empty()),
            voice,
            provider: named,
            // The request's tenant, else the one this client was made for.
            tenant_id,
        };
        debug!(
            url = %url,
            text_len = text.len(),
            language,
            voice,
            "Sending synthesis request to remote TTS service"
        );
        match self.post(&url, &body).await? {
            Ok(audio) => Ok(audio),
            // This node's own provider choice is a preference, not a
            // request that must be told: at a tenant's speech cap it is
            // asked again without it (or the voice, which is that
            // provider's), so the server's default speaks and a call is
            // never silent (`docs/SPEECH_CAPS.md`, `docs/DEEP_TESTING_2.md`
            // D4). A provider the caller named is still refused.
            Err((429, error)) if provider.is_none() && error.contains("speech_cap_reached") => {
                warn!(
                    provider = named.unwrap_or_default(),
                    "This node's TTS provider is at the tenant's speech cap; the server's default speaks"
                );
                let fallback = SynthesizeRequest {
                    text,
                    language: Some(language).filter(|l| !l.is_empty()),
                    voice: None,
                    provider: None,
                    tenant_id,
                };
                match self.post(&url, &fallback).await? {
                    Ok(audio) => Ok(audio),
                    Err((status, error)) => {
                        bail!("Remote TTS service returned {status} — {error}")
                    }
                }
            }
            Err((status, error)) => bail!("Remote TTS service returned {status} — {error}"),
        }
    }

    async fn list_voices(&self, language: &str) -> Result<Vec<VoiceInfo>> {
        self.voices_of(language, None, None).await
    }

    async fn providers(&self) -> Result<Vec<crate::tts::ProviderInfo>> {
        let response = self
            .http
            .get(format!("{}/v1/providers", self.url))
            .bearer_auth(&self.auth_token)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("Remote TTS providers: {e}"))?;
        if !response.status().is_success() {
            bail!("Remote TTS providers: {}", response.status());
        }
        Ok(response.json().await?)
    }

    async fn voices_of(
        &self,
        language: &str,
        provider: Option<&str>,
        tenant: Option<&str>,
    ) -> Result<Vec<VoiceInfo>> {
        let url = format!("{}/v1/voices", self.url);
        let mut query_params = vec![("language", language.to_string())];
        if let Some(tenant) = tenant {
            query_params.push(("tenant_id", tenant.to_string()));
        }
        if let Some(provider) = provider.or(self.provider_override.as_deref()) {
            query_params.push(("provider", provider.to_string()));
        }

        let response = self
            .http
            .get(&url)
            .bearer_auth(&self.auth_token)
            .query(&query_params)
            .send()
            .await;

        match response {
            Ok(resp) if resp.status().is_success() => match resp.json::<Vec<VoiceInfo>>().await {
                Ok(voices) => Ok(voices),
                Err(error) => {
                    warn!(error = %error, "Failed to decode remote TTS voices response");
                    Ok(Vec::new())
                }
            },
            Ok(resp) => {
                warn!(status = %resp.status(), "Remote TTS voices endpoint returned error");
                Ok(Vec::new())
            }
            Err(e) => {
                warn!(error = %e, "Failed to reach remote TTS service for voice list");
                Ok(Vec::new())
            }
        }
    }
}

#[cfg(test)]
mod cap_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A TTS server whose tenant is at its cap on `elevenlabs`: a request
    /// naming it is refused 429, any other is spoken. Returns its URL and
    /// the providers each request named.
    async fn capped_server() -> (String, Arc<Mutex<Vec<Option<String>>>>) {
        use axum::{routing::post, Json, Router};
        let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let log = Arc::clone(&seen);
        let app = Router::new().route(
            "/v1/synthesize",
            post(move |Json(body): Json<serde_json::Value>| {
                let log = Arc::clone(&log);
                async move {
                    let provider = body["provider"].as_str().map(str::to_string);
                    log.lock().unwrap().push(provider.clone());
                    if provider.as_deref() == Some("elevenlabs") {
                        (
                            axum::http::StatusCode::TOO_MANY_REQUESTS,
                            r#"{"code":"speech_cap_reached"}"#.to_string(),
                        )
                    } else {
                        (axum::http::StatusCode::OK, "RIFFaudio".to_string())
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}"), seen)
    }

    #[tokio::test]
    async fn a_nodes_own_provider_at_a_cap_gives_way_to_the_default() {
        let (url, seen) = capped_server().await;
        let tts = RemoteTtsProvider::new(
            url,
            "token".into(),
            Some("elevenlabs".into()),
            Some("tenant-1".into()),
        )
        .unwrap();
        let audio = tts
            .synthesize("Welcome", "en", Some("rachel"))
            .await
            .unwrap();
        assert_eq!(audio, b"RIFFaudio");
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some("elevenlabs".to_string()), None]
        );
    }

    #[tokio::test]
    async fn a_provider_the_caller_names_is_still_refused_at_its_cap() {
        let (url, seen) = capped_server().await;
        let tts = RemoteTtsProvider::new(url, "token".into(), None, None).unwrap();
        let refused = tts
            .synthesize_with("Welcome", "en", None, Some("tenant-1"), Some("elevenlabs"))
            .await
            .unwrap_err()
            .to_string();
        assert!(refused.contains("429"), "{refused}");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
}
