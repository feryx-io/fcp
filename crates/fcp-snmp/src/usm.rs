//! The User-based Security Model (RFC 3414) with SHA-2 (RFC 7860) and AES
//! (RFC 3826): keys from passwords, localized to an engine, the message
//! authentication code, and the scoped PDU's encryption.
//!
//! MD5 and DES are not here (`docs/SNMP.md` §6 Q12): a user with either
//! cannot be made.

use aes::cipher::KeyIvInit;
use hmac::{KeyInit, Mac};
use sha2::Digest;

use crate::SnmpError;

/// How a message is authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthProtocol {
    /// HMAC-SHA-96, for older managers.
    Sha1,
    /// HMAC-SHA-224 (usmHMAC128SHA224AuthProtocol).
    Sha224,
    /// HMAC-SHA-256 (usmHMAC192SHA256AuthProtocol), the default.
    Sha256,
    /// HMAC-SHA-384 (usmHMAC256SHA384AuthProtocol).
    Sha384,
    /// HMAC-SHA-512 (usmHMAC384SHA512AuthProtocol).
    Sha512,
}

impl AuthProtocol {
    /// Every protocol, for tests that try each.
    pub const ALL: [AuthProtocol; 5] = [
        AuthProtocol::Sha1,
        AuthProtocol::Sha224,
        AuthProtocol::Sha256,
        AuthProtocol::Sha384,
        AuthProtocol::Sha512,
    ];

    /// The length of `msgAuthenticationParameters`: the HMAC truncated.
    pub fn mac_len(self) -> usize {
        match self {
            AuthProtocol::Sha1 => 12,
            AuthProtocol::Sha224 => 16,
            AuthProtocol::Sha256 => 24,
            AuthProtocol::Sha384 => 32,
            AuthProtocol::Sha512 => 48,
        }
    }

    /// The name net-snmp gives it (`-a`, `createUser`).
    pub fn net_snmp_name(self) -> &'static str {
        match self {
            AuthProtocol::Sha1 => "SHA",
            AuthProtocol::Sha224 => "SHA-224",
            AuthProtocol::Sha256 => "SHA-256",
            AuthProtocol::Sha384 => "SHA-384",
            AuthProtocol::Sha512 => "SHA-512",
        }
    }

    fn hash(self, data: &[u8]) -> Vec<u8> {
        match self {
            AuthProtocol::Sha1 => sha1::Sha1::digest(data).to_vec(),
            AuthProtocol::Sha224 => sha2::Sha224::digest(data).to_vec(),
            AuthProtocol::Sha256 => sha2::Sha256::digest(data).to_vec(),
            AuthProtocol::Sha384 => sha2::Sha384::digest(data).to_vec(),
            AuthProtocol::Sha512 => sha2::Sha512::digest(data).to_vec(),
        }
    }

    /// RFC 3414 A.2: the password repeated to a megabyte, hashed.
    pub fn password_to_key(self, password: &[u8]) -> Vec<u8> {
        fn stretched<D: Digest>(password: &[u8]) -> Vec<u8> {
            let mut hasher = D::new();
            let mut block = [0u8; 64];
            let mut at = 0usize;
            let mut done = 0usize;
            while done < 1_048_576 {
                for b in block.iter_mut() {
                    *b = password[at % password.len()];
                    at += 1;
                }
                hasher.update(block);
                done += 64;
            }
            hasher.finalize().to_vec()
        }
        match self {
            AuthProtocol::Sha1 => stretched::<sha1::Sha1>(password),
            AuthProtocol::Sha224 => stretched::<sha2::Sha224>(password),
            AuthProtocol::Sha256 => stretched::<sha2::Sha256>(password),
            AuthProtocol::Sha384 => stretched::<sha2::Sha384>(password),
            AuthProtocol::Sha512 => stretched::<sha2::Sha512>(password),
        }
    }

    /// RFC 3414 A.2: `Kul = H(Ku || engineID || Ku)`.
    pub fn localize(self, ku: &[u8], engine_id: &[u8]) -> Vec<u8> {
        let mut data = Vec::with_capacity(ku.len() * 2 + engine_id.len());
        data.extend_from_slice(ku);
        data.extend_from_slice(engine_id);
        data.extend_from_slice(ku);
        self.hash(&data)
    }

    /// The HMAC of `message` under `key`, truncated to [`Self::mac_len`].
    pub fn mac(self, key: &[u8], message: &[u8]) -> Vec<u8> {
        fn hmac<M: Mac + KeyInit>(key: &[u8], message: &[u8]) -> Vec<u8> {
            let mut mac =
                <M as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length");
            mac.update(message);
            mac.finalize().into_bytes().to_vec()
        }
        let mut out = match self {
            AuthProtocol::Sha1 => hmac::<hmac::Hmac<sha1::Sha1>>(key, message),
            AuthProtocol::Sha224 => hmac::<hmac::Hmac<sha2::Sha224>>(key, message),
            AuthProtocol::Sha256 => hmac::<hmac::Hmac<sha2::Sha256>>(key, message),
            AuthProtocol::Sha384 => hmac::<hmac::Hmac<sha2::Sha384>>(key, message),
            AuthProtocol::Sha512 => hmac::<hmac::Hmac<sha2::Sha512>>(key, message),
        };
        out.truncate(self.mac_len());
        out
    }
}

/// How a scoped PDU is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrivProtocol {
    /// AES-128 in CFB mode (RFC 3826), the default.
    Aes128,
    /// AES-192, its key extended as Blumenthal's draft does (net-snmp's
    /// `AES-192`; Cisco's Reeder extension is `AES-192-C` and not here).
    Aes192,
    /// AES-256, likewise.
    Aes256,
}

impl PrivProtocol {
    /// Every protocol, for tests that try each.
    pub const ALL: [PrivProtocol; 3] = [
        PrivProtocol::Aes128,
        PrivProtocol::Aes192,
        PrivProtocol::Aes256,
    ];

    pub fn key_len(self) -> usize {
        match self {
            PrivProtocol::Aes128 => 16,
            PrivProtocol::Aes192 => 24,
            PrivProtocol::Aes256 => 32,
        }
    }

    /// The name net-snmp gives it (`-x`, `createUser`).
    pub fn net_snmp_name(self) -> &'static str {
        match self {
            PrivProtocol::Aes128 => "AES",
            PrivProtocol::Aes192 => "AES-192",
            PrivProtocol::Aes256 => "AES-256",
        }
    }

    /// The encryption key from the localized privacy key: its first bytes,
    /// the key extended first when it is too short (Blumenthal: append the
    /// hash of everything so far until it is long enough).
    pub fn key(self, auth: AuthProtocol, localized: &[u8]) -> Vec<u8> {
        let mut key = localized.to_vec();
        while key.len() < self.key_len() {
            let more = auth.hash(&key);
            key.extend_from_slice(&more);
        }
        key.truncate(self.key_len());
        key
    }

    /// RFC 3826 §3.1.2.1: the IV is the authoritative engine's boots and
    /// time, then the 64-bit salt sent as `msgPrivacyParameters`.
    fn iv(boots: u32, time: u32, salt: &[u8; 8]) -> [u8; 16] {
        let mut iv = [0u8; 16];
        iv[..4].copy_from_slice(&boots.to_be_bytes());
        iv[4..8].copy_from_slice(&time.to_be_bytes());
        iv[8..].copy_from_slice(salt);
        iv
    }

    pub fn encrypt(self, key: &[u8], boots: u32, time: u32, salt: &[u8; 8], data: &mut [u8]) {
        let iv = Self::iv(boots, time, salt);
        match self {
            PrivProtocol::Aes128 => cfb_mode::Encryptor::<aes::Aes128>::new_from_slices(key, &iv)
                .expect("key and IV lengths")
                .encrypt(data),
            PrivProtocol::Aes192 => cfb_mode::Encryptor::<aes::Aes192>::new_from_slices(key, &iv)
                .expect("key and IV lengths")
                .encrypt(data),
            PrivProtocol::Aes256 => cfb_mode::Encryptor::<aes::Aes256>::new_from_slices(key, &iv)
                .expect("key and IV lengths")
                .encrypt(data),
        }
    }

    pub fn decrypt(
        self,
        key: &[u8],
        boots: u32,
        time: u32,
        salt: &[u8],
        data: &mut [u8],
    ) -> Result<(), SnmpError> {
        let salt: [u8; 8] = salt
            .try_into()
            .map_err(|_| SnmpError::Decode("privacy parameters are not 8 bytes".into()))?;
        let iv = Self::iv(boots, time, &salt);
        match self {
            PrivProtocol::Aes128 => cfb_mode::Decryptor::<aes::Aes128>::new_from_slices(key, &iv)
                .expect("key and IV lengths")
                .decrypt(data),
            PrivProtocol::Aes192 => cfb_mode::Decryptor::<aes::Aes192>::new_from_slices(key, &iv)
                .expect("key and IV lengths")
                .decrypt(data),
            PrivProtocol::Aes256 => cfb_mode::Decryptor::<aes::Aes256>::new_from_slices(key, &iv)
                .expect("key and IV lengths")
                .decrypt(data),
        }
        Ok(())
    }
}

/// An SNMPv3 user: a name and, for each of authentication and privacy, a
/// protocol and a password. Each password's key (`Ku`) is made once here,
/// the megabyte of hashing done at construction, and localized cheaply to
/// each engine after.
#[derive(Clone)]
pub struct UsmUser {
    pub name: String,
    auth: Option<(AuthProtocol, Vec<u8>)>,
    privacy: Option<(PrivProtocol, Vec<u8>)>,
}

impl std::fmt::Debug for UsmUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsmUser")
            .field("name", &self.name)
            .field("auth", &self.auth.as_ref().map(|(p, _)| p))
            .field("privacy", &self.privacy.as_ref().map(|(p, _)| p))
            .finish()
    }
}

/// The shortest password RFC 3414 §11.2 allows.
pub const MIN_PASSWORD_LEN: usize = 8;

impl UsmUser {
    /// A user with neither (noAuthNoPriv).
    pub fn without_security(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            auth: None,
            privacy: None,
        }
    }

    /// A user who authenticates (authNoPriv), and encrypts when `privacy`
    /// is given (authPriv). Privacy without authentication does not exist
    /// in USM.
    pub fn new(
        name: impl Into<String>,
        auth: AuthProtocol,
        auth_password: &str,
        privacy: Option<(PrivProtocol, &str)>,
    ) -> Result<Self, SnmpError> {
        let check = |what: &str, password: &str| {
            if password.len() < MIN_PASSWORD_LEN {
                Err(SnmpError::Config(format!(
                    "the {what} password is shorter than {MIN_PASSWORD_LEN} characters"
                )))
            } else {
                Ok(())
            }
        };
        check("authentication", auth_password)?;
        let privacy = match privacy {
            Some((protocol, password)) => {
                check("privacy", password)?;
                Some((protocol, auth.password_to_key(password.as_bytes())))
            }
            None => None,
        };
        Ok(Self {
            name: name.into(),
            auth: Some((auth, auth.password_to_key(auth_password.as_bytes()))),
            privacy,
        })
    }

    pub fn auth_protocol(&self) -> Option<AuthProtocol> {
        self.auth.as_ref().map(|(p, _)| *p)
    }

    pub fn priv_protocol(&self) -> Option<PrivProtocol> {
        self.privacy.as_ref().map(|(p, _)| *p)
    }

    /// The user's keys for messages whose authoritative engine is
    /// `engine_id`.
    pub fn localized(&self, engine_id: &[u8]) -> LocalizedUser {
        let auth = self
            .auth
            .as_ref()
            .map(|(p, ku)| (*p, p.localize(ku, engine_id)));
        let privacy = match (&self.auth, &self.privacy) {
            (Some((a, _)), Some((p, ku))) => Some((*p, p.key(*a, &a.localize(ku, engine_id)))),
            _ => None,
        };
        LocalizedUser {
            name: self.name.clone(),
            auth,
            privacy,
        }
    }
}

/// A user's keys for one authoritative engine.
#[derive(Clone)]
pub struct LocalizedUser {
    pub name: String,
    pub auth: Option<(AuthProtocol, Vec<u8>)>,
    pub privacy: Option<(PrivProtocol, Vec<u8>)>,
}

impl std::fmt::Debug for LocalizedUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalizedUser")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 3414 A.3.2: "maplesyrup" localized to engine
    /// 00 00 00 00 00 00 00 00 00 00 00 02 with SHA-1.
    #[test]
    fn the_rfc_3414_sha_1_key_is_localized_as_the_rfc_says() {
        let ku = AuthProtocol::Sha1.password_to_key(b"maplesyrup");
        assert_eq!(hex::encode(&ku), "9fb5cc0381497b3793528939ff788d5d79145211");
        let engine = hex::decode("000000000000000000000002").unwrap();
        let kul = AuthProtocol::Sha1.localize(&ku, &engine);
        assert_eq!(
            hex::encode(&kul),
            "6695febc9288e36282235fc7151f128497b38f3f"
        );
    }

    #[test]
    fn a_short_password_is_refused() {
        assert!(UsmUser::new("u", AuthProtocol::Sha256, "short", None).is_err());
        assert!(UsmUser::new(
            "u",
            AuthProtocol::Sha256,
            "long enough",
            Some((PrivProtocol::Aes128, "short"))
        )
        .is_err());
    }

    #[test]
    fn a_privacy_key_is_extended_only_when_short() {
        let kul = vec![7u8; 20];
        let k = PrivProtocol::Aes256.key(AuthProtocol::Sha1, &kul);
        assert_eq!(k.len(), 32);
        assert_eq!(&k[..20], &kul[..]);
        assert_eq!(&k[20..], &AuthProtocol::Sha1.hash(&kul)[..12]);
        let kul = vec![7u8; 64];
        assert_eq!(
            PrivProtocol::Aes256.key(AuthProtocol::Sha512, &kul),
            kul[..32].to_vec()
        );
    }
}
