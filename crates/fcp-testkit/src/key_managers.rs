//! Stand-ins for the cloud key managers FCP can keep its keys and secrets in
//! (`docs/KEY_MANAGEMENT.md`, phase K0):
//!
//! - [`StandInGcp`]: Cloud KMS (`:encrypt`, `:decrypt`), Secret Manager
//!   (`…/versions/<v>:access`) and the GCE metadata server's token, on one
//!   server. Point the clients' endpoints at [`StandInGcp::url`], and
//!   `GCE_METADATA_HOST` at [`StandInGcp::metadata_host`].
//! - [`StandInAws`]: KMS (`TrentService.Encrypt`, `Decrypt`,
//!   `GenerateDataKey`) and Secrets Manager (`secretsmanager.GetSecretValue`)
//!   over the AWS JSON 1.1 protocol, on one server. The SDK's `endpoint_url`
//!   goes to [`StandInAws::url`].
//!
//! Neither cloud can be reached from CI, so FCP's tests use these.
//!
//! Each stand-in speaks the routes FCP uses, in the cloud's shapes and with
//! its error kinds:
//! - GCP: `PERMISSION_DENIED`, `NOT_FOUND`, `FAILED_PRECONDITION`,
//!   `INVALID_ARGUMENT`, `RESOURCE_EXHAUSTED`, `UNAVAILABLE`.
//! - AWS: `AccessDeniedException`, `NotFoundException`,
//!   `DisabledException`, `KMSInvalidStateException`,
//!   `InvalidCiphertextException`, `IncorrectKeyException`,
//!   `ThrottlingException`, `ResourceNotFoundException`,
//!   `InvalidRequestException`.
//!
//! Who is calling is a principal:
//! - GCP: a bearer token the test made with [`StandInGcp::token_for`], or
//!   the metadata server's default service account.
//! - AWS: the access key in the request's SigV4 `Authorization` header, from
//!   [`StandInAws::credentials_for`]. The signature itself is not checked.
//!
//! A principal can use only what it was granted. Keys have versions that
//! rotate, and versions or keys can be disabled or destroyed. Encryption is
//! real AES-256-GCM under per-version key material that never leaves the
//! stand-in, so a ciphertext opens only with the key and version that made
//! it. Every request is logged ([`KeyCall`]), so a test can count what a
//! node asked for.
//!
//! Ciphertexts are the stand-in's own format, not the clouds'. FCP treats
//! them as opaque bytes, as it must.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

// ─────────────────────────────── Shared ───────────────────────────────

/// What a principal may do with a key or a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyOp {
    /// Encrypt (and, at AWS, `GenerateDataKey`).
    Encrypt,
    Decrypt,
    /// Read a secret's value.
    Access,
}

/// A request the stand-in answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCall {
    /// `encrypt`, `decrypt`, `generate_data_key`, `access`, `token`.
    pub op: String,
    /// The key or secret named (as the request named it).
    pub resource: String,
    /// Who asked, when known.
    pub principal: Option<String>,
    /// The HTTP status answered.
    pub status: u16,
}

/// The state of a key version or a secret version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionState {
    Enabled,
    Disabled,
    Destroyed,
}

impl VersionState {
    fn gcp(self) -> &'static str {
        match self {
            Self::Enabled => "ENABLED",
            Self::Disabled => "DISABLED",
            Self::Destroyed => "DESTROYED",
        }
    }
}

/// What a test may make the next requests do.
#[derive(Default)]
struct Faults {
    /// Answer this many requests as over the quota.
    throttle: u32,
    /// Answer this many requests as the service being unavailable.
    unavailable: u32,
}

impl Faults {
    /// The fault to answer with, if one is pending: `Some(true)` for a
    /// throttle, `Some(false)` for unavailable.
    fn take(&mut self) -> Option<bool> {
        if self.unavailable > 0 {
            self.unavailable -= 1;
            return Some(false);
        }
        if self.throttle > 0 {
            self.throttle -= 1;
            return Some(true);
        }
        None
    }
}

/// One key version's material: 32 random bytes, never sent anywhere.
struct Material {
    state: VersionState,
    key: [u8; 32],
}

impl Material {
    fn new() -> Self {
        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        Self {
            state: VersionState::Enabled,
            key,
        }
    }
}

/// A ciphertext: `magic | key index | version | nonce | AES-256-GCM(plaintext)`,
/// the key index and version bound as associated data with the caller's own.
fn seal(
    magic: &[u8; 4],
    key_index: u32,
    version: u32,
    m: &Material,
    plaintext: &[u8],
    aad: &[u8],
) -> Vec<u8> {
    let mut header = Vec::with_capacity(12);
    header.extend_from_slice(magic);
    header.extend_from_slice(&key_index.to_be_bytes());
    header.extend_from_slice(&version.to_be_bytes());
    let mut nonce = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let aead = Aes256Gcm::new_from_slice(&m.key).expect("32-byte key");
    let mut bound = header.clone();
    bound.extend_from_slice(aad);
    let ct = aead
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: plaintext,
                aad: &bound,
            },
        )
        .expect("encrypt");
    let mut out = header;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// The key index and version a ciphertext names, if it is one of ours.
fn header(magic: &[u8; 4], blob: &[u8]) -> Option<(u32, u32)> {
    if blob.len() < 12 + 12 + 16 || &blob[..4] != magic {
        return None;
    }
    let key = u32::from_be_bytes(blob[4..8].try_into().ok()?);
    let version = u32::from_be_bytes(blob[8..12].try_into().ok()?);
    Some((key, version))
}

fn open(m: &Material, blob: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let (head, rest) = blob.split_at(12);
    let (nonce, ct) = rest.split_at(12);
    let aead = Aes256Gcm::new_from_slice(&m.key).ok()?;
    let mut bound = head.to_vec();
    bound.extend_from_slice(aad);
    aead.decrypt(
        &Nonce::from(<[u8; 12]>::try_from(nonce).ok()?),
        Payload {
            msg: ct,
            aad: &bound,
        },
    )
    .ok()
}

/// CRC-32C (Castagnoli), as Google's APIs carry it for integrity.
pub fn crc32c(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0x82F6_3B78
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

async fn serve(app: Router) -> anyhow::Result<String> {
    serve_on(app, "127.0.0.1:0", None).await
}

/// Serve on `bind`, the URL naming `host` (an address others reach it
/// by) in place of the bound one when given.
async fn serve_on(app: Router, bind: &str, host: Option<&str>) -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let local = listener.local_addr()?;
    let url = match host {
        Some(h) => format!("http://{h}:{}", local.port()),
        None => format!("http://{local}"),
    };
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(url)
}

fn random_token(prefix: &str) -> String {
    format!("{prefix}{}", uuid::Uuid::new_v4().simple())
}

// ──────────────────────────────── GCP ────────────────────────────────

/// A Cloud KMS key: its versions, one of them primary.
struct GcpKey {
    index: u32,
    versions: BTreeMap<u32, Material>,
    primary: u32,
}

/// A Secret Manager secret: its versions' payloads and states.
struct GcpSecret {
    versions: BTreeMap<u32, (VersionState, Vec<u8>)>,
}

#[derive(Default)]
struct GcpData {
    /// Project id → project number.
    projects: HashMap<String, u64>,
    /// `projects/<id>/locations/<l>/keyRings/<r>/cryptoKeys/<k>` → key.
    keys: HashMap<String, GcpKey>,
    /// `projects/<id>/secrets/<s>` → secret.
    secrets: HashMap<String, GcpSecret>,
    /// Bearer token → principal.
    tokens: HashMap<String, String>,
    /// Tokens whose scopes reach no Cloud API (a VM with default scopes).
    narrow_tokens: HashSet<String>,
    /// (principal, resource) → what it may do.
    grants: HashMap<(String, String), HashSet<KeyOp>>,
    /// The metadata server's service account, and whether its token has
    /// the `cloud-platform` scope.
    default_account: Option<(String, bool)>,
    calls: Vec<KeyCall>,
    faults: Faults,
}

/// Cloud KMS, Secret Manager and the GCE metadata token on one server.
pub struct StandInGcp {
    url: String,
    state: Arc<Mutex<GcpData>>,
}

fn gcp_error(code: u16, status: &str, message: &str) -> Response {
    let http = StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST);
    (
        http,
        Json(json!({"error": {"code": code, "message": message, "status": status}})),
    )
        .into_response()
}

impl StandInGcp {
    pub async fn start() -> anyhow::Result<Self> {
        Self::start_on("127.0.0.1:0", None).await
    }

    /// On `bind` (`0.0.0.0:<port>` for containers to reach it), its URL
    /// naming `host` when given: the compose stack's leg in the nightly.
    pub async fn start_on(bind: &str, host: Option<&str>) -> anyhow::Result<Self> {
        let state = Arc::new(Mutex::new(GcpData::default()));
        let app = Router::new()
            .fallback(gcp_route)
            .with_state(Arc::clone(&state));
        let url = serve_on(app, bind, host).await?;
        Ok(Self { url, state })
    }

    /// The base URL for both Cloud KMS and Secret Manager.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// `host:port`, for `GCE_METADATA_HOST`.
    pub fn metadata_host(&self) -> &str {
        self.url.trim_start_matches("http://")
    }

    fn project_number(d: &mut GcpData, project: &str) -> u64 {
        let next = 100_000_000_000 + d.projects.len() as u64 + 1;
        *d.projects.entry(project.to_string()).or_insert(next)
    }

    /// Make a key with one enabled version; returns its resource name.
    pub fn create_key(&self, project: &str, location: &str, ring: &str, key: &str) -> String {
        let name =
            format!("projects/{project}/locations/{location}/keyRings/{ring}/cryptoKeys/{key}");
        let mut d = self.state.lock().unwrap();
        Self::project_number(&mut d, project);
        let index = d.keys.len() as u32 + 1;
        let mut versions = BTreeMap::new();
        versions.insert(1, Material::new());
        d.keys.insert(
            name.clone(),
            GcpKey {
                index,
                versions,
                primary: 1,
            },
        );
        name
    }

    /// A new primary version, as automatic rotation makes; older versions
    /// keep decrypting. Returns the new version's number.
    pub fn rotate_key(&self, key: &str) -> u32 {
        let mut d = self.state.lock().unwrap();
        let k = d.keys.get_mut(key).expect("no such key");
        let next = k.versions.keys().max().copied().unwrap_or(0) + 1;
        k.versions.insert(next, Material::new());
        k.primary = next;
        next
    }

    /// Set a key version's state (disable, re-enable, destroy).
    pub fn set_key_version(&self, key: &str, version: u32, state: VersionState) {
        let mut d = self.state.lock().unwrap();
        let k = d.keys.get_mut(key).expect("no such key");
        let m = k.versions.get_mut(&version).expect("no such version");
        m.state = state;
        if state == VersionState::Destroyed {
            m.key = [0u8; 32];
        }
    }

    /// Add a version to a secret (making the secret if it is new); returns
    /// the version's number.
    pub fn put_secret(&self, project: &str, secret: &str, value: &[u8]) -> u32 {
        let name = format!("projects/{project}/secrets/{secret}");
        let mut d = self.state.lock().unwrap();
        Self::project_number(&mut d, project);
        let s = d.secrets.entry(name).or_insert_with(|| GcpSecret {
            versions: BTreeMap::new(),
        });
        let next = s.versions.keys().max().copied().unwrap_or(0) + 1;
        s.versions
            .insert(next, (VersionState::Enabled, value.to_vec()));
        next
    }

    /// Set a secret version's state.
    pub fn set_secret_version(
        &self,
        project: &str,
        secret: &str,
        version: u32,
        state: VersionState,
    ) {
        let name = format!("projects/{project}/secrets/{secret}");
        let mut d = self.state.lock().unwrap();
        let v = d
            .secrets
            .get_mut(&name)
            .and_then(|s| s.versions.get_mut(&version))
            .expect("no such secret version");
        v.0 = state;
        if state == VersionState::Destroyed {
            v.1.clear();
        }
    }

    /// A bearer token that acts as `principal`.
    pub fn token_for(&self, principal: &str) -> String {
        let token = random_token("ya29.stand-in.");
        self.state
            .lock()
            .unwrap()
            .tokens
            .insert(token.clone(), principal.to_string());
        token
    }

    /// The metadata server's service account. `cloud_platform` false is a
    /// VM made with the default scopes: it gets a token, and every KMS or
    /// Secret Manager call with it is refused for its scopes.
    pub fn set_default_account(&self, principal: &str, cloud_platform: bool) {
        self.state.lock().unwrap().default_account = Some((principal.to_string(), cloud_platform));
    }

    /// Grant `principal` the ops on a key or secret (by resource name:
    /// a key's, or `projects/<p>/secrets/<s>`).
    pub fn grant(&self, principal: &str, resource: &str, ops: &[KeyOp]) {
        self.state
            .lock()
            .unwrap()
            .grants
            .entry((principal.to_string(), resource.to_string()))
            .or_default()
            .extend(ops.iter().copied());
    }

    /// Take every grant `principal` has on `resource` away.
    pub fn revoke(&self, principal: &str, resource: &str) {
        self.state
            .lock()
            .unwrap()
            .grants
            .remove(&(principal.to_string(), resource.to_string()));
    }

    /// Answer the next `n` API requests 429 `RESOURCE_EXHAUSTED`.
    pub fn throttle(&self, n: u32) {
        self.state.lock().unwrap().faults.throttle = n;
    }

    /// Answer the next `n` API requests 503 `UNAVAILABLE`.
    pub fn unavailable(&self, n: u32) {
        self.state.lock().unwrap().faults.unavailable = n;
    }

    /// Every request answered so far.
    pub fn calls(&self) -> Vec<KeyCall> {
        self.state.lock().unwrap().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.state.lock().unwrap().calls.clear();
    }
}

fn b64_field(body: &Value, field: &str) -> Result<Vec<u8>, Box<Response>> {
    match body.get(field).and_then(Value::as_str) {
        Some(s) => B64.decode(s).map_err(|_| {
            Box::new(gcp_error(
                400,
                "INVALID_ARGUMENT",
                &format!("Invalid value at '{field}': not base64"),
            ))
        }),
        None => Ok(Vec::new()),
    }
}

/// The CRC-32C a request sent for `field`, checked against `data`: `Ok(true)`
/// when sent and right, `Ok(false)` when not sent.
fn checked_crc(body: &Value, field: &str, data: &[u8]) -> Result<bool, Box<Response>> {
    let Some(sent) = body.get(field) else {
        return Ok(false);
    };
    let sent: u64 = sent
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| sent.as_u64())
        .ok_or_else(|| {
            Box::new(gcp_error(
                400,
                "INVALID_ARGUMENT",
                &format!("Invalid value at '{field}'"),
            ))
        })?;
    if sent != crc32c(data) as u64 {
        return Err(Box::new(gcp_error(
            400,
            "INVALID_ARGUMENT",
            &format!(
                "The checksum in field {field} did not match the data in field {}.",
                field.trim_end_matches("Crc32c")
            ),
        )));
    }
    Ok(true)
}

async fn gcp_route(
    State(state): State<Arc<Mutex<GcpData>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().to_string();

    // The metadata server.
    if let Some(rest) = path.strip_prefix("/computeMetadata/v1/") {
        if headers.get("metadata-flavor").and_then(|v| v.to_str().ok()) != Some("Google") {
            return (
                StatusCode::FORBIDDEN,
                "Missing Metadata-Flavor:Google header.",
            )
                .into_response();
        }
        let mut d = state.lock().unwrap();
        let Some((principal, wide)) = d.default_account.clone() else {
            return (StatusCode::NOT_FOUND, "no service account").into_response();
        };
        let answer = match rest {
            "instance/service-accounts/default/token" => {
                let token = random_token("ya29.metadata.");
                d.tokens.insert(token.clone(), principal.clone());
                if !wide {
                    d.narrow_tokens.insert(token.clone());
                }
                d.calls.push(KeyCall {
                    op: "token".into(),
                    resource: "metadata".into(),
                    principal: Some(principal),
                    status: 200,
                });
                Json(json!({"access_token": token, "expires_in": 3599, "token_type": "Bearer"}))
                    .into_response()
            }
            "instance/service-accounts/default/email" => principal.into_response(),
            "instance/service-accounts/default/scopes" => if wide {
                "https://www.googleapis.com/auth/cloud-platform\n".to_string()
            } else {
                "https://www.googleapis.com/auth/devstorage.read_only\nhttps://www.googleapis.com/auth/logging.write\n".to_string()
            }
            .into_response(),
            "project/project-id" => d
                .projects
                .keys()
                .next()
                .cloned()
                .unwrap_or_else(|| "stand-in-project".into())
                .into_response(),
            _ => (StatusCode::NOT_FOUND, "not found").into_response(),
        };
        let mut answer = answer;
        answer
            .headers_mut()
            .insert("metadata-flavor", "Google".parse().unwrap());
        return answer;
    }

    let Some(rest) = path.strip_prefix("/v1/") else {
        return gcp_error(404, "NOT_FOUND", "unknown route");
    };
    let (resource, verb) = match rest.rsplit_once(':') {
        Some((r, v)) => (r.to_string(), v.to_string()),
        None => return gcp_error(404, "NOT_FOUND", "unknown route"),
    };
    let op = match (method.as_str(), verb.as_str()) {
        ("POST", "encrypt") => "encrypt",
        ("POST", "decrypt") => "decrypt",
        ("GET", "access") => "access",
        _ => return gcp_error(404, "NOT_FOUND", "unknown route"),
    };

    let mut d = state.lock().unwrap();
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    let principal = token.as_ref().and_then(|t| d.tokens.get(t).cloned());
    let answer = gcp_api(
        &mut d,
        op,
        &resource,
        token.as_deref(),
        principal.as_deref(),
        &body,
    );
    d.calls.push(KeyCall {
        op: op.into(),
        resource,
        principal,
        status: answer.status().as_u16(),
    });
    answer
}

fn gcp_api(
    d: &mut GcpData,
    op: &str,
    resource: &str,
    token: Option<&str>,
    principal: Option<&str>,
    body: &[u8],
) -> Response {
    let Some(principal) = principal else {
        return gcp_error(
            401,
            "UNAUTHENTICATED",
            "Request had invalid authentication credentials. Expected OAuth 2 access token.",
        );
    };
    if token.is_some_and(|t| d.narrow_tokens.contains(t)) {
        return gcp_error(
            403,
            "PERMISSION_DENIED",
            "Request had insufficient authentication scopes.",
        );
    }
    if let Some(throttled) = d.faults.take() {
        return if throttled {
            gcp_error(
                429,
                "RESOURCE_EXHAUSTED",
                "Quota exceeded for quota metric 'Cryptographic requests'.",
            )
        } else {
            gcp_error(503, "UNAVAILABLE", "The service is currently unavailable.")
        };
    }
    let body: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => return gcp_error(400, "INVALID_ARGUMENT", "Invalid JSON payload received."),
        }
    };
    match op {
        "encrypt" | "decrypt" => gcp_kms(d, op, resource, principal, &body),
        _ => gcp_access(d, resource, principal),
    }
}

fn allowed(
    grants: &HashMap<(String, String), HashSet<KeyOp>>,
    principal: &str,
    resource: &str,
    op: KeyOp,
) -> bool {
    grants
        .get(&(principal.to_string(), resource.to_string()))
        .is_some_and(|ops| ops.contains(&op))
}

fn gcp_kms(d: &mut GcpData, op: &str, resource: &str, principal: &str, body: &Value) -> Response {
    // Encrypt may name a version; it is the key that is granted.
    let key_name = match resource.split_once("/cryptoKeyVersions/") {
        Some((k, _)) => k.to_string(),
        None => resource.to_string(),
    };
    let (needed, perm) = if op == "encrypt" {
        (KeyOp::Encrypt, "cloudkms.cryptoKeyVersions.useToEncrypt")
    } else {
        (KeyOp::Decrypt, "cloudkms.cryptoKeyVersions.useToDecrypt")
    };
    if !d.keys.contains_key(&key_name) || !allowed(&d.grants, principal, &key_name, needed) {
        return gcp_error(
            403,
            "PERMISSION_DENIED",
            &format!("Permission '{perm}' denied on resource '{key_name}' (or it may not exist)."),
        );
    }
    let aad = match b64_field(body, "additionalAuthenticatedData") {
        Ok(a) => a,
        Err(e) => return *e,
    };
    let aad_checked = match checked_crc(body, "additionalAuthenticatedDataCrc32c", &aad) {
        Ok(c) => c,
        Err(e) => return *e,
    };
    let key = d.keys.get(&key_name).expect("checked");
    if op == "encrypt" {
        let plaintext = match b64_field(body, "plaintext") {
            Ok(p) => p,
            Err(e) => return *e,
        };
        if plaintext.len() > 64 * 1024 {
            return gcp_error(
                400,
                "INVALID_ARGUMENT",
                "The plaintext is larger than 64 KiB.",
            );
        }
        let plain_checked = match checked_crc(body, "plaintextCrc32c", &plaintext) {
            Ok(c) => c,
            Err(e) => return *e,
        };
        let version = match resource.split_once("/cryptoKeyVersions/") {
            Some((_, v)) => match v.parse::<u32>() {
                Ok(v) if key.versions.contains_key(&v) => v,
                _ => return gcp_error(404, "NOT_FOUND", &format!("{resource} not found.")),
            },
            None => key.primary,
        };
        let m = &key.versions[&version];
        if m.state != VersionState::Enabled {
            return gcp_error(
                400,
                "FAILED_PRECONDITION",
                &format!(
                    "{key_name}/cryptoKeyVersions/{version} is not enabled, current state is: {}.",
                    m.state.gcp()
                ),
            );
        }
        let ct = seal(b"GKMS", key.index, version, m, &plaintext, &aad);
        Json(json!({
            "name": format!("{key_name}/cryptoKeyVersions/{version}"),
            "ciphertext": B64.encode(&ct),
            "ciphertextCrc32c": crc32c(&ct).to_string(),
            "verifiedPlaintextCrc32c": plain_checked,
            "verifiedAdditionalAuthenticatedDataCrc32c": aad_checked,
            "protectionLevel": "SOFTWARE",
        }))
        .into_response()
    } else {
        let ct = match b64_field(body, "ciphertext") {
            Ok(c) => c,
            Err(e) => return *e,
        };
        if let Err(e) = checked_crc(body, "ciphertextCrc32c", &ct) {
            return *e;
        }
        let invalid = || {
            gcp_error(
                400,
                "INVALID_ARGUMENT",
                "Decryption failed: the ciphertext is invalid.",
            )
        };
        let Some((index, version)) = header(b"GKMS", &ct) else {
            return invalid();
        };
        if index != key.index {
            return invalid();
        }
        let Some(m) = key.versions.get(&version) else {
            return invalid();
        };
        if m.state != VersionState::Enabled {
            return gcp_error(
                400,
                "FAILED_PRECONDITION",
                &format!(
                    "{key_name}/cryptoKeyVersions/{version} is not enabled, current state is: {}.",
                    m.state.gcp()
                ),
            );
        }
        let Some(plaintext) = open(m, &ct, &aad) else {
            return invalid();
        };
        Json(json!({
            "plaintext": B64.encode(&plaintext),
            "plaintextCrc32c": crc32c(&plaintext).to_string(),
            "usedPrimary": version == key.primary,
            "protectionLevel": "SOFTWARE",
        }))
        .into_response()
    }
}

fn gcp_access(d: &mut GcpData, resource: &str, principal: &str) -> Response {
    // projects/<p>/secrets/<s>/versions/<v>, <p> an id or a number.
    let parts: Vec<&str> = resource.split('/').collect();
    let ["projects", project, "secrets", secret, "versions", version] = parts[..] else {
        return gcp_error(404, "NOT_FOUND", "unknown route");
    };
    let project_id = match d
        .projects
        .iter()
        .find(|(id, n)| *id == project || n.to_string() == project)
    {
        Some((id, _)) => id.clone(),
        None => project.to_string(),
    };
    let name = format!("projects/{project_id}/secrets/{secret}");
    if !allowed(&d.grants, principal, &name, KeyOp::Access) {
        return gcp_error(
            403,
            "PERMISSION_DENIED",
            &format!("Permission 'secretmanager.versions.access' denied for resource '{resource}' (or it may not exist)."),
        );
    }
    let number = d.projects.get(&project_id).copied().unwrap_or(0);
    let Some(s) = d.secrets.get(&name) else {
        return gcp_error(
            404,
            "NOT_FOUND",
            &format!("Secret [projects/{number}/secrets/{secret}] not found or has no versions."),
        );
    };
    let chosen = if version == "latest" {
        s.versions
            .iter()
            .rev()
            .find(|(_, (st, _))| *st == VersionState::Enabled)
            .map(|(v, _)| *v)
    } else {
        version
            .parse::<u32>()
            .ok()
            .filter(|v| s.versions.contains_key(v))
    };
    let Some(v) = chosen else {
        return gcp_error(
            404,
            "NOT_FOUND",
            &format!(
                "Secret Version [projects/{number}/secrets/{secret}/versions/{version}] not found."
            ),
        );
    };
    let (st, data) = &s.versions[&v];
    if *st != VersionState::Enabled {
        return gcp_error(
            400,
            "FAILED_PRECONDITION",
            &format!(
                "Secret Version [projects/{number}/secrets/{secret}/versions/{v}] is in {} state.",
                st.gcp()
            ),
        );
    }
    Json(json!({
        "name": format!("projects/{number}/secrets/{secret}/versions/{v}"),
        "payload": {"data": B64.encode(data), "dataCrc32c": crc32c(data).to_string()},
    }))
    .into_response()
}

// ──────────────────────────────── AWS ────────────────────────────────

/// An AWS KMS key: its backing keys, the newest one used to encrypt.
struct AwsKey {
    index: u32,
    id: String,
    arn: String,
    enabled: bool,
    pending_deletion: bool,
    backing: BTreeMap<u32, Material>,
}

/// A Secrets Manager secret.
struct AwsSecret {
    arn: String,
    name: String,
    /// Version id → (created at, string or binary value, stages).
    versions: Vec<AwsSecretVersion>,
    deleted: bool,
}

struct AwsSecretVersion {
    id: String,
    created: f64,
    string: Option<String>,
    binary: Option<Vec<u8>>,
    stages: Vec<String>,
}

#[derive(Default)]
struct AwsData {
    keys: Vec<AwsKey>,
    /// `alias/<name>` → key id.
    aliases: HashMap<String, String>,
    secrets: Vec<AwsSecret>,
    /// Access key id → (secret access key, principal).
    credentials: HashMap<String, (String, String)>,
    /// (principal, key ARN or secret ARN) → ops.
    grants: HashMap<(String, String), HashSet<KeyOp>>,
    calls: Vec<KeyCall>,
    faults: Faults,
}

/// AWS KMS and Secrets Manager on one server.
pub struct StandInAws {
    url: String,
    region: String,
    account: String,
    state: Arc<Mutex<AwsData>>,
}

struct AwsCtx {
    region: String,
    account: String,
}

fn aws_error(code: u16, kind: &str, message: &str) -> Response {
    let http = StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST);
    let mut r = (
        http,
        [("content-type", "application/x-amz-json-1.1")],
        serde_json::to_string(&json!({"__type": kind, "message": message})).unwrap(),
    )
        .into_response();
    r.headers_mut()
        .insert("x-amzn-errortype", kind.parse().unwrap());
    r
}

fn aws_ok(body: Value) -> Response {
    (
        StatusCode::OK,
        [("content-type", "application/x-amz-json-1.1")],
        serde_json::to_string(&body).unwrap(),
    )
        .into_response()
}

impl StandInAws {
    /// An account `123456789012` in `us-east-1`.
    pub async fn start() -> anyhow::Result<Self> {
        let region = "us-east-1".to_string();
        let account = "123456789012".to_string();
        let state = Arc::new(Mutex::new(AwsData::default()));
        let ctx = Arc::new(AwsCtx {
            region: region.clone(),
            account: account.clone(),
        });
        let app = Router::new()
            .fallback(aws_route)
            .with_state((Arc::clone(&state), ctx));
        let url = serve(app).await?;
        Ok(Self {
            url,
            region,
            account,
            state,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    /// An access key and secret that act as `principal` (a role's name, say).
    pub fn credentials_for(&self, principal: &str) -> (String, String) {
        let id = format!(
            "AKIA{}",
            uuid::Uuid::new_v4().simple().to_string()[..16].to_uppercase()
        );
        let secret = random_token("");
        self.state
            .lock()
            .unwrap()
            .credentials
            .insert(id.clone(), (secret.clone(), principal.to_string()));
        (id, secret)
    }

    /// Make a key, with `alias/<alias>` naming it when given; returns its ARN.
    pub fn create_key(&self, alias: Option<&str>) -> String {
        let mut d = self.state.lock().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let arn = format!("arn:aws:kms:{}:{}:key/{id}", self.region, self.account);
        let mut backing = BTreeMap::new();
        backing.insert(1, Material::new());
        let index = d.keys.len() as u32 + 1;
        d.keys.push(AwsKey {
            index,
            id: id.clone(),
            arn: arn.clone(),
            enabled: true,
            pending_deletion: false,
            backing,
        });
        if let Some(alias) = alias {
            d.aliases.insert(format!("alias/{alias}"), id);
        }
        arn
    }

    /// A new backing key, as automatic rotation makes; old ciphertexts
    /// still decrypt.
    pub fn rotate_key(&self, arn: &str) {
        let mut d = self.state.lock().unwrap();
        let k = d
            .keys
            .iter_mut()
            .find(|k| k.arn == arn)
            .expect("no such key");
        let next = k.backing.keys().max().copied().unwrap_or(0) + 1;
        k.backing.insert(next, Material::new());
    }

    pub fn set_key_enabled(&self, arn: &str, enabled: bool) {
        let mut d = self.state.lock().unwrap();
        d.keys
            .iter_mut()
            .find(|k| k.arn == arn)
            .expect("no such key")
            .enabled = enabled;
    }

    /// Schedule the key for deletion: every use is refused from now on.
    pub fn schedule_key_deletion(&self, arn: &str) {
        let mut d = self.state.lock().unwrap();
        d.keys
            .iter_mut()
            .find(|k| k.arn == arn)
            .expect("no such key")
            .pending_deletion = true;
    }

    /// A new version of a secret as `AWSCURRENT` (the old one becomes
    /// `AWSPREVIOUS`), making the secret if it is new; returns the secret's ARN.
    pub fn put_secret(&self, name: &str, value: &str) -> String {
        self.put_secret_value(name, Some(value.to_string()), None)
    }

    /// The same, with a binary value.
    pub fn put_secret_binary(&self, name: &str, value: &[u8]) -> String {
        self.put_secret_value(name, None, Some(value.to_vec()))
    }

    fn put_secret_value(
        &self,
        name: &str,
        string: Option<String>,
        binary: Option<Vec<u8>>,
    ) -> String {
        let mut d = self.state.lock().unwrap();
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
        let pos = match d.secrets.iter().position(|s| s.name == name) {
            Some(p) => p,
            None => {
                let suffix: String = uuid::Uuid::new_v4().simple().to_string()[..6].to_string();
                d.secrets.push(AwsSecret {
                    arn: format!(
                        "arn:aws:secretsmanager:{}:{}:secret:{name}-{suffix}",
                        self.region, self.account
                    ),
                    name: name.to_string(),
                    versions: Vec::new(),
                    deleted: false,
                });
                d.secrets.len() - 1
            }
        };
        let s = &mut d.secrets[pos];
        for v in &mut s.versions {
            v.stages.retain(|st| st != "AWSPREVIOUS");
            for st in &mut v.stages {
                if st == "AWSCURRENT" {
                    *st = "AWSPREVIOUS".into();
                }
            }
        }
        s.versions.push(AwsSecretVersion {
            id: uuid::Uuid::new_v4().to_string(),
            created: now,
            string,
            binary,
            stages: vec!["AWSCURRENT".into()],
        });
        s.arn.clone()
    }

    /// Mark a secret deleted (in its recovery window).
    pub fn delete_secret(&self, name: &str) {
        let mut d = self.state.lock().unwrap();
        d.secrets
            .iter_mut()
            .find(|s| s.name == name)
            .expect("no such secret")
            .deleted = true;
    }

    /// Grant `principal` the ops on a key (by ARN) or a secret (by ARN).
    pub fn grant(&self, principal: &str, arn: &str, ops: &[KeyOp]) {
        self.state
            .lock()
            .unwrap()
            .grants
            .entry((principal.to_string(), arn.to_string()))
            .or_default()
            .extend(ops.iter().copied());
    }

    pub fn revoke(&self, principal: &str, arn: &str) {
        self.state
            .lock()
            .unwrap()
            .grants
            .remove(&(principal.to_string(), arn.to_string()));
    }

    /// Answer the next `n` requests `ThrottlingException`.
    pub fn throttle(&self, n: u32) {
        self.state.lock().unwrap().faults.throttle = n;
    }

    /// Answer the next `n` requests 500, as the service failing does.
    pub fn unavailable(&self, n: u32) {
        self.state.lock().unwrap().faults.unavailable = n;
    }

    pub fn calls(&self) -> Vec<KeyCall> {
        self.state.lock().unwrap().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.state.lock().unwrap().calls.clear();
    }
}

/// The access key id of a SigV4 `Authorization` header.
fn sigv4_access_key(headers: &HeaderMap) -> Option<String> {
    let auth = headers.get("authorization")?.to_str().ok()?;
    let rest = auth.strip_prefix("AWS4-HMAC-SHA256 ")?;
    let cred = rest
        .split(',')
        .map(str::trim)
        .find_map(|p| p.strip_prefix("Credential="))?;
    Some(cred.split('/').next()?.to_string())
}

type AwsState = (Arc<Mutex<AwsData>>, Arc<AwsCtx>);

async fn aws_route(
    State((state, ctx)): State<AwsState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let target = headers
        .get("x-amz-target")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let op = match target.as_str() {
        "TrentService.Encrypt" => "encrypt",
        "TrentService.Decrypt" => "decrypt",
        "TrentService.GenerateDataKey" => "generate_data_key",
        "secretsmanager.GetSecretValue" => "access",
        _ => {
            return aws_error(
                400,
                "UnknownOperationException",
                &format!("unknown target {target:?}"),
            )
        }
    };
    let mut d = state.lock().unwrap();
    let principal =
        sigv4_access_key(&headers).and_then(|id| d.credentials.get(&id).map(|(_, p)| p.clone()));
    let body: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
    let resource = body
        .get("KeyId")
        .or_else(|| body.get("SecretId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let answer = aws_api(&mut d, &ctx, op, principal.as_deref(), &body);
    d.calls.push(KeyCall {
        op: op.into(),
        resource,
        principal,
        status: answer.status().as_u16(),
    });
    answer
}

fn aws_api(
    d: &mut AwsData,
    ctx: &AwsCtx,
    op: &str,
    principal: Option<&str>,
    body: &Value,
) -> Response {
    let Some(principal) = principal else {
        return aws_error(
            400,
            "UnrecognizedClientException",
            "The security token included in the request is invalid.",
        );
    };
    if let Some(throttled) = d.faults.take() {
        return if throttled {
            aws_error(400, "ThrottlingException", "Rate exceeded")
        } else if op == "access" {
            aws_error(500, "InternalServiceError", "An internal error occurred.")
        } else {
            aws_error(500, "KMSInternalException", "An internal error occurred.")
        };
    }
    if op == "access" {
        return aws_secret(d, ctx, principal, body);
    }
    aws_kms(d, ctx, op, principal, body)
}

/// The encryption context as associated data: its pairs sorted by key.
fn context_aad(body: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(ctx) = body.get("EncryptionContext").and_then(Value::as_object) {
        let sorted: BTreeMap<_, _> = ctx.iter().collect();
        for (k, v) in sorted {
            out.extend_from_slice(k.as_bytes());
            out.push(0);
            out.extend_from_slice(v.as_str().unwrap_or("").as_bytes());
            out.push(0);
        }
    }
    out
}

/// The key a `KeyId` names: an id, a key ARN, `alias/<name>` or an alias ARN.
fn find_key<'a>(d: &'a AwsData, ctx: &AwsCtx, key_id: &str) -> Option<&'a AwsKey> {
    let alias_prefix = format!("arn:aws:kms:{}:{}:", ctx.region, ctx.account);
    let id = if let Some(alias) = key_id
        .strip_prefix(&alias_prefix)
        .filter(|a| a.starts_with("alias/"))
    {
        d.aliases.get(alias)?.clone()
    } else if key_id.starts_with("alias/") {
        d.aliases.get(key_id)?.clone()
    } else {
        key_id.rsplit('/').next().unwrap_or(key_id).to_string()
    };
    d.keys.iter().find(|k| k.id == id)
}

fn aws_kms(d: &mut AwsData, ctx: &AwsCtx, op: &str, principal: &str, body: &Value) -> Response {
    let aad = context_aad(body);
    let key_id = body.get("KeyId").and_then(Value::as_str);

    // Decrypt finds the key from the ciphertext; a KeyId, when given, must agree.
    if op == "decrypt" {
        let Some(blob) = body
            .get("CiphertextBlob")
            .and_then(Value::as_str)
            .and_then(|b| B64.decode(b).ok())
        else {
            return aws_error(400, "ValidationException", "CiphertextBlob is required");
        };
        let invalid = || aws_error(400, "InvalidCiphertextException", "");
        let Some((index, version)) = header(b"SKMS", &blob) else {
            return invalid();
        };
        let Some(key) = d.keys.iter().find(|k| k.index == index) else {
            return invalid();
        };
        if let Some(named) = key_id {
            match find_key(d, ctx, named) {
                Some(k) if k.index == key.index => {}
                Some(_) => {
                    return aws_error(
                        400,
                        "IncorrectKeyException",
                        "The key ID in the request does not identify a CMK that can perform this operation.",
                    )
                }
                None => return aws_error(400, "NotFoundException", &format!("Key '{named}' does not exist")),
            }
        }
        if !allowed(&d.grants, principal, &key.arn, KeyOp::Decrypt) {
            return aws_error(
                400,
                "AccessDeniedException",
                &format!("User: {principal} is not authorized to perform: kms:Decrypt on resource: {} because no identity-based policy allows the kms:Decrypt action", key.arn),
            );
        }
        if let Some(r) = aws_key_usable(key) {
            return r;
        }
        let Some(m) = key.backing.get(&version) else {
            return invalid();
        };
        let Some(plaintext) = open(m, &blob, &aad) else {
            return invalid();
        };
        return aws_ok(json!({
            "KeyId": key.arn,
            "Plaintext": B64.encode(&plaintext),
            "EncryptionAlgorithm": "SYMMETRIC_DEFAULT",
        }));
    }

    let Some(named) = key_id else {
        return aws_error(400, "ValidationException", "KeyId is required");
    };
    let Some(key) = find_key(d, ctx, named) else {
        return aws_error(
            400,
            "NotFoundException",
            &format!("Key '{named}' does not exist"),
        );
    };
    let action = if op == "encrypt" {
        "kms:Encrypt"
    } else {
        "kms:GenerateDataKey"
    };
    if !allowed(&d.grants, principal, &key.arn, KeyOp::Encrypt) {
        return aws_error(
            400,
            "AccessDeniedException",
            &format!("User: {principal} is not authorized to perform: {action} on resource: {} because no identity-based policy allows the {action} action", key.arn),
        );
    }
    if let Some(r) = aws_key_usable(key) {
        return r;
    }
    let (version, m) = key.backing.iter().next_back().expect("a backing key");
    let plaintext = if op == "encrypt" {
        match body
            .get("Plaintext")
            .and_then(Value::as_str)
            .and_then(|p| B64.decode(p).ok())
        {
            Some(p) if !p.is_empty() && p.len() <= 4096 => p,
            _ => {
                return aws_error(
                    400,
                    "ValidationException",
                    "Plaintext must be 1 to 4096 bytes",
                )
            }
        }
    } else {
        let len = match (
            body.get("KeySpec").and_then(Value::as_str),
            body.get("NumberOfBytes").and_then(Value::as_u64),
        ) {
            (Some("AES_256"), None) => 32,
            (Some("AES_128"), None) => 16,
            (None, Some(n)) if (1..=1024).contains(&n) => n as usize,
            _ => {
                return aws_error(
                    400,
                    "ValidationException",
                    "Specify exactly one of KeySpec or NumberOfBytes",
                )
            }
        };
        let mut p = vec![0u8; len];
        rand::rngs::OsRng.fill_bytes(&mut p);
        p
    };
    let blob = seal(b"SKMS", key.index, *version, m, &plaintext, &aad);
    let mut answer = json!({
        "KeyId": key.arn,
        "CiphertextBlob": B64.encode(&blob),
    });
    if op == "encrypt" {
        answer["EncryptionAlgorithm"] = json!("SYMMETRIC_DEFAULT");
    } else {
        answer["Plaintext"] = json!(B64.encode(&plaintext));
    }
    aws_ok(answer)
}

fn aws_key_usable(key: &AwsKey) -> Option<Response> {
    if key.pending_deletion {
        return Some(aws_error(
            400,
            "KMSInvalidStateException",
            &format!("{} is pending deletion.", key.arn),
        ));
    }
    if !key.enabled {
        return Some(aws_error(
            400,
            "DisabledException",
            &format!("{} is disabled.", key.arn),
        ));
    }
    None
}

fn aws_secret(d: &mut AwsData, ctx: &AwsCtx, principal: &str, body: &Value) -> Response {
    let Some(id) = body.get("SecretId").and_then(Value::as_str) else {
        return aws_error(400, "InvalidParameterException", "SecretId is required");
    };
    // A name, the full ARN, or the ARN without its random suffix.
    let partial_prefix = format!(
        "arn:aws:secretsmanager:{}:{}:secret:",
        ctx.region, ctx.account
    );
    let secret = d.secrets.iter().find(|s| {
        s.name == id
            || s.arn == id
            || id
                .strip_prefix(&partial_prefix)
                .is_some_and(|n| n == s.name)
    });
    let not_found = || {
        aws_error(
            400,
            "ResourceNotFoundException",
            "Secrets Manager can't find the specified secret.",
        )
    };
    let Some(secret) = secret else {
        return not_found();
    };
    if !allowed(&d.grants, principal, &secret.arn, KeyOp::Access) {
        return aws_error(
            400,
            "AccessDeniedException",
            &format!("User: {principal} is not authorized to perform: secretsmanager:GetSecretValue on resource: {id} because no identity-based policy allows the secretsmanager:GetSecretValue action"),
        );
    }
    if secret.deleted {
        return aws_error(
            400,
            "InvalidRequestException",
            "You can't perform this operation on the secret because it was marked for deletion.",
        );
    }
    let by_id = body.get("VersionId").and_then(Value::as_str);
    let stage = body
        .get("VersionStage")
        .and_then(Value::as_str)
        .unwrap_or("AWSCURRENT");
    let version = match by_id {
        Some(v) => secret.versions.iter().find(|x| x.id == v),
        None => secret
            .versions
            .iter()
            .find(|x| x.stages.iter().any(|s| s == stage)),
    };
    let Some(v) = version else {
        return aws_error(
            400,
            "ResourceNotFoundException",
            "Secrets Manager can't find the specified secret value for staging label: AWSCURRENT",
        );
    };
    let mut answer = json!({
        "ARN": secret.arn,
        "Name": secret.name,
        "VersionId": v.id,
        "VersionStages": v.stages,
        "CreatedDate": v.created,
    });
    if let Some(s) = &v.string {
        answer["SecretString"] = json!(s);
    }
    if let Some(b) = &v.binary {
        answer["SecretBinary"] = json!(B64.encode(b));
    }
    aws_ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_the_published_check_value() {
        // RFC 3720 B.4: CRC-32C of "123456789" is 0xE3069283.
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
        assert_eq!(crc32c(b""), 0);
    }

    #[test]
    fn a_ciphertext_opens_only_under_its_own_material_and_aad() {
        let m = Material::new();
        let other = Material::new();
        let ct = seal(b"GKMS", 1, 1, &m, b"secret", b"aad");
        assert_eq!(header(b"GKMS", &ct), Some((1, 1)));
        assert_eq!(header(b"SKMS", &ct), None);
        assert_eq!(open(&m, &ct, b"aad").as_deref(), Some(&b"secret"[..]));
        assert!(open(&m, &ct, b"other").is_none());
        assert!(open(&other, &ct, b"aad").is_none());
        let mut relabelled = ct.clone();
        relabelled[11] = 2; // claims version 2
        assert!(open(&m, &relabelled, b"aad").is_none());
    }
}
