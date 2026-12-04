//! The recovery key (`docs/KEY_MANAGEMENT.md` §3.3): a second way back to
//! the data encryption keys that does not depend on the KEK.
//!
//! An installer gives FCP an age public key (`FCP_RECOVERY_RECIPIENT`,
//! `age1…`) and keeps the private half (`AGE-SECRET-KEY-1…`) off the box.
//! Every DEK is then also wrapped to the recipient. A deployment whose
//! KEK is gone — a destroyed KMS key version, a closed account, a lost
//! local key — unwraps its DEKs with the identity and wraps them under
//! whatever KEK it has now (`fcp-admin --recover`).

use crate::{CryptoError, Result};
use std::str::FromStr;
use zeroize::Zeroizing;

/// The variable naming the recovery recipient.
pub const RECOVERY_RECIPIENT_ENV: &str = "FCP_RECOVERY_RECIPIENT";

/// The public half: what DEKs are wrapped to.
#[derive(Clone)]
pub struct RecoveryRecipient {
    recipient: age::x25519::Recipient,
    text: String,
}

impl std::fmt::Debug for RecoveryRecipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RecoveryRecipient({})", self.text)
    }
}

impl RecoveryRecipient {
    /// `age1…`, as `age-keygen` prints it.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let recipient = age::x25519::Recipient::from_str(text).map_err(|e| {
            CryptoError::Config(format!(
                "{RECOVERY_RECIPIENT_ENV} is not an age recipient (age1…): {e}"
            ))
        })?;
        Ok(Self {
            recipient,
            text: text.to_string(),
        })
    }

    /// `FCP_RECOVERY_RECIPIENT`, when set.
    pub fn from_env() -> Result<Option<Self>> {
        match std::env::var(RECOVERY_RECIPIENT_ENV) {
            Ok(v) if !v.trim().is_empty() => Self::parse(&v).map(Some),
            _ => Ok(None),
        }
    }

    /// The recipient as written (`age1…`): what a row records it was
    /// wrapped to.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Wrap a DEK to the recipient (a binary age file).
    pub fn wrap(&self, dek: &[u8]) -> Result<Vec<u8>> {
        age::encrypt(&self.recipient, dek)
            .map_err(|e| CryptoError::Kek(format!("wrapping to the recovery key: {e}")))
    }
}

/// The private half, read from the file the installer kept.
pub struct RecoveryIdentity {
    identities: Vec<age::x25519::Identity>,
}

impl RecoveryIdentity {
    /// An age identity file: `AGE-SECRET-KEY-1…` lines, with `#` comments
    /// as `age-keygen` writes them.
    pub fn parse(text: &str) -> Result<Self> {
        let identities = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                age::x25519::Identity::from_str(l).map_err(|e| {
                    CryptoError::Config(format!(
                        "the recovery identity is not an age key (AGE-SECRET-KEY-1…): {e}"
                    ))
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if identities.is_empty() {
            return Err(CryptoError::Config(
                "the recovery identity file holds no AGE-SECRET-KEY-1… line".into(),
            ));
        }
        Ok(Self { identities })
    }

    /// The recipients these identities answer for.
    pub fn recipients(&self) -> Vec<String> {
        self.identities
            .iter()
            .map(|i| i.to_public().to_string())
            .collect()
    }

    /// Unwrap a DEK wrapped to one of these identities' recipients.
    pub fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let mut last = None;
        for identity in &self.identities {
            match age::decrypt(identity, wrapped) {
                Ok(dek) => return Ok(Zeroizing::new(dek)),
                Err(e) => last = Some(e),
            }
        }
        Err(CryptoError::Kek(format!(
            "the recovery identity does not open this key: {}",
            last.map(|e| e.to_string()).unwrap_or_default()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use age::secrecy::ExposeSecret;

    #[test]
    fn a_key_wrapped_to_the_recipient_opens_with_its_identity_only() {
        let identity = age::x25519::Identity::generate();
        let recipient = RecoveryRecipient::parse(&identity.to_public().to_string()).unwrap();
        let file = format!(
            "# created: now\n# public key: {}\n{}\n",
            recipient.as_str(),
            identity.to_string().expose_secret()
        );
        let mine = RecoveryIdentity::parse(&file).unwrap();
        assert_eq!(mine.recipients(), vec![recipient.as_str().to_string()]);
        let wrapped = recipient.wrap(&[7u8; 32]).unwrap();
        assert_eq!(&mine.unwrap(&wrapped).unwrap()[..], &[7u8; 32]);

        let other = age::x25519::Identity::generate();
        let theirs = RecoveryIdentity::parse(other.to_string().expose_secret()).unwrap();
        assert!(theirs.unwrap(&wrapped).is_err());
        assert!(RecoveryRecipient::parse("age1nope").is_err());
        assert!(RecoveryIdentity::parse("# nothing\n").is_err());
    }
}
