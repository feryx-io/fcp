//! Encryption-at-rest management contract.
//!
//! The cipher itself lives in `fcp-crypto` and is applied inside the storage
//! backend; this trait is what the admin API uses to inspect the key ring,
//! rotate the active data encryption key, and re-seal stored secrets.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Snapshot of a backend's encryption state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EncryptionStatus {
    /// Whether secret columns are sealed on write.
    pub enabled: bool,
    /// `none`, `local`, `aws-kms` or `gcp-kms`.
    pub provider: String,
    /// Identifier of the key-encryption key wrapping the DEKs.
    pub kek_id: Option<String>,
    /// DEK used for new writes.
    pub active_key_id: Option<String>,
    /// Every DEK the backend can read with, oldest first.
    pub key_ids: Vec<String>,
    /// `table.column` names that are sealed.
    pub sealed_columns: Vec<String>,
    /// The recovery key's public half (`age1…`) every key is also wrapped
    /// to, when one is set (`FCP_RECOVERY_RECIPIENT`).
    #[serde(default)]
    pub recovery_recipient: Option<String>,
    /// Every key in the ring as stored, oldest first: what wraps it and
    /// whether the recovery key holds a copy (`docs/KEY_MANAGEMENT.md` K4).
    #[serde(default)]
    pub keys: Vec<DataKeyInfo>,
}

/// One data encryption key in the ring.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DataKeyInfo {
    /// `dek-…`.
    pub id: String,
    /// The KEK that wraps it now (`local:…`, `gcp-kms:…`, `aws-kms:…`):
    /// one other than the status's `kek_id` is a key waiting for a rewrap.
    pub kek_id: String,
    /// When it was made (RFC 3339).
    pub created_at: String,
    /// The key new values are sealed with.
    pub active: bool,
    /// Whether it is also wrapped to the recovery key set now.
    pub recoverable: bool,
}

impl EncryptionStatus {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            provider: "none".to_string(),
            kek_id: None,
            active_key_id: None,
            key_ids: Vec::new(),
            sealed_columns: Vec::new(),
            recovery_recipient: None,
            keys: Vec::new(),
        }
    }
}

/// Outcome of a bulk re-seal pass.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReencryptReport {
    /// Rows rewritten with the active DEK (were plaintext or an older DEK).
    pub rewritten: u64,
    /// Rows already sealed with the active DEK.
    pub already_current: u64,
    /// Per-column breakdown of rewritten rows (`table.column` → count).
    /// `[column, rows]` pairs.
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<Vec<serde_json::Value>>))]
    pub by_column: Vec<(String, u64)>,
}

/// Outcome of moving the key ring to a new KEK.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RewrapReport {
    /// Keys the previous KEK wrapped, now wrapped by the current one.
    pub rewrapped: u64,
    /// Keys the current KEK already wrapped.
    pub already_current: u64,
    /// Keys neither KEK here wraps (ids): values sealed with them cannot be
    /// read until a node with their KEK rewraps them.
    pub unreadable: Vec<String>,
}

/// Key-ring management for a storage backend.
#[async_trait]
pub trait EncryptionStore: Send + Sync {
    async fn encryption_status(&self) -> anyhow::Result<EncryptionStatus>;

    /// Create a new DEK, make it active for new writes, and keep the old
    /// ones for reads. Returns the new status. Fails when encryption is
    /// disabled.
    async fn rotate_encryption_key(&self) -> anyhow::Result<EncryptionStatus>;

    /// Rewrite every stored secret that is plaintext or sealed with a
    /// non-active DEK using the active one. Fails when encryption is
    /// disabled.
    async fn reencrypt_secrets(&self) -> anyhow::Result<ReencryptReport>;

    /// Move every data encryption key the previous KEK wrapped
    /// (`FCP_PREVIOUS_MASTER_KEY`, `FCP_PREVIOUS_AWS_KMS_KEY_ID`) to the
    /// current one. Fails when encryption is disabled.
    async fn rewrap_encryption_keys(&self) -> anyhow::Result<RewrapReport>;

    /// Seal one value with the active DEK, for a credential that lives in
    /// a configuration file rather than a column (the E911 validator's
    /// bearer token, `docs/E911_BLOCK_2.md` §7). Fails when encryption is
    /// disabled: there would be nothing to seal it with.
    async fn seal_secret(&self, _plaintext: &str) -> anyhow::Result<String> {
        anyhow::bail!("Encryption at rest is not enabled on this deployment")
    }

    /// Open a value sealed by [`EncryptionStore::seal_secret`]. Plaintext
    /// passes through, so a deployment without encryption reads its
    /// configuration unchanged.
    async fn open_secret(&self, value: &str) -> anyhow::Result<String> {
        Ok(value.to_string())
    }
}
