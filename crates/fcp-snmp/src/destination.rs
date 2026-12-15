//! A kept destination (`fcp_core::snmp`) as the sender speaks to it.

use std::net::SocketAddr;
use std::time::Duration;

use fcp_core::snmp::{SnmpAuth, SnmpDestination, SnmpNotify, SnmpPrivacy, SnmpVersion};

use crate::sender::{Destination, Security};
use crate::usm::{AuthProtocol, PrivProtocol, UsmUser};
use crate::SnmpError;

pub fn auth_protocol(a: SnmpAuth) -> AuthProtocol {
    match a {
        SnmpAuth::Sha1 => AuthProtocol::Sha1,
        SnmpAuth::Sha224 => AuthProtocol::Sha224,
        SnmpAuth::Sha256 => AuthProtocol::Sha256,
        SnmpAuth::Sha384 => AuthProtocol::Sha384,
        SnmpAuth::Sha512 => AuthProtocol::Sha512,
    }
}

pub fn priv_protocol(p: SnmpPrivacy) -> Option<PrivProtocol> {
    match p {
        SnmpPrivacy::None => None,
        SnmpPrivacy::Aes128 => Some(PrivProtocol::Aes128),
        SnmpPrivacy::Aes192 => Some(PrivProtocol::Aes192),
        SnmpPrivacy::Aes256 => Some(PrivProtocol::Aes256),
    }
}

/// How `d` is spoken to. The v3 user's keys are made here: a megabyte of
/// hashing per password, so make it once per destination, not per trap.
pub fn security(d: &SnmpDestination) -> Result<Security, SnmpError> {
    match d.version {
        SnmpVersion::V2c => Ok(Security::Community(
            d.community
                .clone()
                .filter(|c| !c.is_empty())
                .ok_or_else(|| SnmpError::Config("SNMPv2c needs a community".into()))?,
        )),
        SnmpVersion::V3 => {
            let user = d
                .user
                .as_ref()
                .ok_or_else(|| SnmpError::Config("SNMPv3 needs a user".into()))?;
            let privacy = priv_protocol(user.privacy).map(|p| (p, user.privacy_password.as_str()));
            Ok(Security::Usm(UsmUser::new(
                user.name.clone(),
                auth_protocol(user.auth),
                &user.auth_password,
                privacy,
            )?))
        }
    }
}

/// The manager's address: `host` resolved, the first address taken.
pub async fn resolve(host: &str, port: u16) -> Result<SocketAddr, SnmpError> {
    let target = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut found = tokio::net::lookup_host(target)
        .await
        .map_err(|e| SnmpError::Config(format!("{host}: {e}")))?;
    found
        .next()
        .ok_or_else(|| SnmpError::Config(format!("{host} has no address")))
}

/// The sender's destination for `d`, its host resolved now.
pub async fn to_wire(d: &SnmpDestination) -> Result<Destination, SnmpError> {
    let address = resolve(&d.host, d.port).await?;
    Ok(Destination {
        address,
        security: security(d)?,
        inform: d.notify == SnmpNotify::Inform,
        timeout: Duration::from_millis(u64::from(d.timeout_ms.max(100))),
        retries: d.retries,
    })
}
