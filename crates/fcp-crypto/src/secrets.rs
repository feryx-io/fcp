//! The clients behind `fcp_core::secrets` (`docs/KEY_MANAGEMENT.md` §3.4):
//! Google's Secret Manager for `gcp-sm://` and AWS Secrets Manager for
//! `aws-sm://`, each built with its cloud's feature (`gcp-kms`, `aws-kms`),
//! on the same credential chain as that cloud's KMS.
//!
//! [`startup`] is the first line of every binary's `main`: it installs the
//! fetcher and puts every reference in the environment's place before the
//! runtime starts, or exits naming the variable it could not read.

use std::time::{Duration, Instant};

use fcp_core::secrets::{SecretFetcher, SecretRef};

/// How long a secret manager that cannot be reached is waited for before
/// startup fails (Q11), as KMS is.
pub const SECRETS_STARTUP_WAIT: Duration = Duration::from_secs(60);

/// What went wrong with one fetch: worth trying again, or not.
#[cfg_attr(not(any(feature = "gcp-kms", feature = "aws-kms")), allow(dead_code))]
enum FetchError {
    Unavailable(String),
    Refused(String),
}

/// The fetcher over both clouds' clients.
#[derive(Debug, Default)]
pub struct CloudSecrets {
    wait: Option<Duration>,
}

impl CloudSecrets {
    pub fn new() -> Self {
        Self::default()
    }

    /// The wait for an unreachable manager, in place of
    /// [`SECRETS_STARTUP_WAIT`] (tests).
    pub fn with_wait(wait: Duration) -> Self {
        Self { wait: Some(wait) }
    }
}

impl SecretFetcher for CloudSecrets {
    fn fetch_all(&self, refs: &[SecretRef]) -> Vec<anyhow::Result<Vec<u8>>> {
        let refs = refs.to_vec();
        let count = refs.len();
        let wait = self.wait.unwrap_or(SECRETS_STARTUP_WAIT);
        // A runtime of its own on a thread of its own, so this works before
        // a binary's runtime starts and from inside one alike.
        let joined = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| anyhow::anyhow!("a runtime for fetching secrets: {e}"))?;
            Ok::<_, anyhow::Error>(runtime.block_on(fetch_all(refs, wait)))
        })
        .join();
        match joined {
            Ok(Ok(answers)) => answers,
            Ok(Err(e)) => (0..count).map(|_| Err(anyhow::anyhow!("{e:#}"))).collect(),
            Err(_) => (0..count)
                .map(|_| Err(anyhow::anyhow!("fetching secrets panicked")))
                .collect(),
        }
    }
}

/// Install [`CloudSecrets`] and resolve the environment; on failure print
/// why, naming the variable and its reference, and exit 1. The first line
/// of every binary's `main`, before its runtime and its logging start.
pub fn startup() {
    fcp_core::secrets::set_fetcher(Box::new(CloudSecrets::new()));
    match fcp_core::secrets::resolve_environment() {
        Ok(names) if names.is_empty() => {}
        Ok(names) => eprintln!("secrets: read {} from a secret manager", names.join(", ")),
        Err(e) => {
            eprintln!("secrets: {e:#}");
            std::process::exit(1);
        }
    }
}

async fn fetch_all(refs: Vec<SecretRef>, wait: Duration) -> Vec<anyhow::Result<Vec<u8>>> {
    let clients = Clients::for_refs(&refs).await;
    let mut tasks = tokio::task::JoinSet::new();
    for (i, r) in refs.iter().cloned().enumerate() {
        let clients = clients.clone();
        tasks.spawn(async move { (i, fetch_waiting(&clients, &r, wait).await) });
    }
    let mut answers: Vec<Option<anyhow::Result<Vec<u8>>>> = (0..refs.len()).map(|_| None).collect();
    while let Some(joined) = tasks.join_next().await {
        if let Ok((i, answer)) = joined {
            answers[i] = Some(answer);
        }
    }
    answers
        .into_iter()
        .map(|a| a.unwrap_or_else(|| Err(anyhow::anyhow!("the fetch did not finish"))))
        .collect()
}

/// One secret, an unavailable manager tried again (the delay doubling from
/// 0.5 s to 10 s) until `wait` has passed.
async fn fetch_waiting(
    clients: &Clients,
    r: &SecretRef,
    wait: Duration,
) -> anyhow::Result<Vec<u8>> {
    let started = Instant::now();
    let mut delay = Duration::from_millis(500);
    loop {
        // A client retries on its own, so an attempt is bounded by the time
        // left (at least a second), or one attempt could outlast the wait.
        let left = wait
            .saturating_sub(started.elapsed())
            .max(Duration::from_secs(1));
        let attempt = match tokio::time::timeout(left, clients.fetch(r)).await {
            Ok(answer) => answer,
            Err(_) => Err(FetchError::Unavailable(format!(
                "no answer in {} s",
                left.as_secs()
            ))),
        };
        match attempt {
            Ok(bytes) => return Ok(bytes),
            Err(FetchError::Refused(why)) => anyhow::bail!("{why}"),
            Err(FetchError::Unavailable(why)) => {
                let waited = started.elapsed();
                if waited >= wait {
                    anyhow::bail!("{why} (waited {} s)", waited.as_secs());
                }
                tokio::time::sleep(delay.min(wait - waited)).await;
                delay = (delay * 2).min(Duration::from_secs(10));
            }
        }
    }
}

/// A JSON secret's one key, as text (a string as itself, anything else as
/// its JSON).
fn json_key(value: &[u8], key: &str) -> Result<Vec<u8>, FetchError> {
    let json: serde_json::Value = serde_json::from_slice(value).map_err(|_| {
        FetchError::Refused(format!("the secret is not JSON, so it has no key {key:?}"))
    })?;
    match json.get(key) {
        Some(serde_json::Value::String(s)) => Ok(s.clone().into_bytes()),
        Some(other) => Ok(other.to_string().into_bytes()),
        None => Err(FetchError::Refused(format!(
            "the secret's JSON has no key {key:?}"
        ))),
    }
}

#[derive(Clone)]
struct Clients {
    #[cfg(feature = "gcp-kms")]
    gcp: Option<Result<gcp::Client, String>>,
    #[cfg(feature = "aws-kms")]
    aws: Option<aws_sdk_secretsmanager::Client>,
}

impl Clients {
    async fn for_refs(refs: &[SecretRef]) -> Self {
        #[cfg(feature = "gcp-kms")]
        let gcp = if refs.iter().any(|r| matches!(r, SecretRef::Gcp { .. })) {
            Some(gcp::Client::from_env().await)
        } else {
            None
        };
        #[cfg(feature = "aws-kms")]
        let aws = if refs.iter().any(|r| matches!(r, SecretRef::Aws { .. })) {
            let config = aws_config::load_from_env().await;
            Some(aws_sdk_secretsmanager::Client::new(&config))
        } else {
            None
        };
        let _ = refs;
        Self {
            #[cfg(feature = "gcp-kms")]
            gcp,
            #[cfg(feature = "aws-kms")]
            aws,
        }
    }

    async fn fetch(&self, r: &SecretRef) -> Result<Vec<u8>, FetchError> {
        match r {
            #[cfg(feature = "gcp-kms")]
            SecretRef::Gcp { version } => match self.gcp.as_ref() {
                Some(Ok(client)) => client.access(version).await,
                Some(Err(why)) => Err(FetchError::Unavailable(why.clone())),
                None => Err(FetchError::Unavailable("no Secret Manager client".into())),
            },
            #[cfg(not(feature = "gcp-kms"))]
            SecretRef::Gcp { .. } => Err(FetchError::Refused(
                "this program was built without Google Cloud support (the gcp-kms feature)".into(),
            )),
            #[cfg(feature = "aws-kms")]
            SecretRef::Aws { id, key } => {
                let client = self
                    .aws
                    .as_ref()
                    .ok_or_else(|| FetchError::Unavailable("no Secrets Manager client".into()))?;
                let value = aws::get(client, id).await?;
                match key {
                    Some(key) => json_key(&value, key),
                    None => Ok(value),
                }
            }
            #[cfg(not(feature = "aws-kms"))]
            SecretRef::Aws { key, .. } => {
                let _ = (key, json_key);
                Err(FetchError::Refused(
                    "this program was built without AWS support (the aws-kms feature)".into(),
                ))
            }
        }
    }
}

#[cfg(feature = "gcp-kms")]
mod gcp {
    //! Secret Manager on Application Default Credentials, as Cloud KMS.
    //! `FCP_GCP_SECRET_MANAGER_ENDPOINT` replaces
    //! `https://secretmanager.googleapis.com` (a private endpoint, a test).

    use super::FetchError;
    use google_cloud_secretmanager_v1::client::SecretManagerService;

    #[derive(Clone)]
    pub struct Client(SecretManagerService);

    impl Client {
        pub async fn from_env() -> Result<Self, String> {
            // `fetch_waiting` retries an unavailable manager itself, on its
            // own schedule and within its wait; the client's retries (jittered
            // backoff, the token fetch's too) would spend that wait unseen.
            let mut builder = SecretManagerService::builder()
                .with_retry_policy(google_cloud_gax::retry_policy::NeverRetry);
            if let Ok(endpoint) = std::env::var("FCP_GCP_SECRET_MANAGER_ENDPOINT") {
                if !endpoint.trim().is_empty() {
                    builder = builder.with_endpoint(endpoint);
                }
            }
            builder
                .build()
                .await
                .map(Client)
                .map_err(|e| format!("Secret Manager client: {e}"))
        }

        pub async fn access(&self, version: &str) -> Result<Vec<u8>, FetchError> {
            let out = self
                .0
                .access_secret_version()
                .set_name(version)
                .send()
                .await
                .map_err(classify)?;
            let payload = out
                .payload
                .ok_or_else(|| FetchError::Refused("Secret Manager answered no payload".into()))?;
            if let Some(sum) = payload.data_crc32c {
                if sum != crate::kek::gcp::crc32c(&payload.data) as i64 {
                    return Err(FetchError::Unavailable(
                        "Secret Manager's answer failed its CRC-32C check".into(),
                    ));
                }
            }
            Ok(payload.data.to_vec())
        }
    }

    /// A refusal (a 4xx other than 429) or everything else, as for KMS.
    fn classify(e: google_cloud_secretmanager_v1::Error) -> FetchError {
        let refused = e
            .http_status_code()
            .is_some_and(|c| (400..500).contains(&c) && c != 429)
            && !e.is_exhausted()
            && !e.is_timeout();
        if refused {
            FetchError::Refused(format!("{e}"))
        } else {
            FetchError::Unavailable(format!("{e}"))
        }
    }
}

#[cfg(feature = "aws-kms")]
mod aws {
    //! Secrets Manager on the default AWS chain, as AWS KMS; the standard
    //! `AWS_ENDPOINT_URL_SECRETS_MANAGER` points it elsewhere.

    use super::FetchError;
    use aws_sdk_secretsmanager::error::{ProvideErrorMetadata, SdkError};

    const TRANSIENT: &[&str] = &["ThrottlingException", "InternalServiceError"];

    pub async fn get(
        client: &aws_sdk_secretsmanager::Client,
        id: &str,
    ) -> Result<Vec<u8>, FetchError> {
        let out = client
            .get_secret_value()
            .secret_id(id)
            .send()
            .await
            .map_err(|e| {
                let shown = aws_sdk_secretsmanager::error::DisplayErrorContext(&e).to_string();
                let transient = match &e {
                    SdkError::ServiceError(s) => {
                        s.err().code().is_some_and(|c| TRANSIENT.contains(&c))
                    }
                    _ => true,
                };
                if transient {
                    FetchError::Unavailable(shown)
                } else {
                    FetchError::Refused(shown)
                }
            })?;
        if let Some(s) = out.secret_string() {
            return Ok(s.as_bytes().to_vec());
        }
        if let Some(b) = out.secret_binary() {
            return Ok(b.as_ref().to_vec());
        }
        Err(FetchError::Refused("the secret has no value".into()))
    }
}
