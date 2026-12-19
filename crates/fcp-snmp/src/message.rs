//! SNMP messages on the wire: v2c (RFC 1901) and v3 with USM (RFC 3412,
//! RFC 3414), encoded and decoded with `rasn-snmp`'s ASN.1 types.

use rasn::types::{Integer, ObjectIdentifier, OctetString};
use rasn_smi::v1::{Counter, Gauge, IpAddress, TimeTicks};
use rasn_smi::v2::{ApplicationSyntax, Counter64, ObjectSyntax, SimpleSyntax};
use rasn_snmp::v2;
use rasn_snmp::v3;

use crate::usm::LocalizedUser;
use crate::SnmpError;

/// A value in a varbind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Integer(i64),
    OctetString(Vec<u8>),
    Oid(Vec<u32>),
    IpAddress([u8; 4]),
    Counter32(u32),
    Gauge32(u32),
    TimeTicks(u32),
    Counter64(u64),
    /// `unSpecified` (NULL): what a request names without a value.
    Null,
    NoSuchObject,
    NoSuchInstance,
    EndOfMibView,
}

impl Value {
    pub fn text(text: impl AsRef<str>) -> Self {
        Value::OctetString(text.as_ref().as_bytes().to_vec())
    }

    /// The value as text, when it is an octet string of UTF-8.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::OctetString(bytes) => std::str::from_utf8(bytes).ok(),
            _ => None,
        }
    }
}

/// An OID and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Varbind {
    pub oid: Vec<u32>,
    pub value: Value,
}

impl Varbind {
    pub fn new(oid: &[u32], value: Value) -> Self {
        Self {
            oid: oid.to_vec(),
            value,
        }
    }
}

/// Which PDU a message carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PduKind {
    Get,
    GetNext,
    /// `non-repeaters` is carried in `error_status` and
    /// `max-repetitions` in `error_index`, where the wire has them.
    GetBulk,
    Set,
    Response,
    Trap,
    Inform,
    Report,
}

/// A PDU: its kind, request id and varbinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdu {
    pub kind: PduKind,
    pub request_id: i32,
    pub error_status: u32,
    pub error_index: u32,
    pub varbinds: Vec<Varbind>,
}

impl Pdu {
    pub fn new(kind: PduKind, request_id: i32, varbinds: Vec<Varbind>) -> Self {
        Self {
            kind,
            request_id,
            error_status: 0,
            error_index: 0,
            varbinds,
        }
    }

    /// The value of the varbind named `oid`.
    pub fn value(&self, oid: &[u32]) -> Option<&Value> {
        self.varbinds
            .iter()
            .find(|v| v.oid == oid)
            .map(|v| &v.value)
    }
}

/// `msgFlags` (RFC 3412 §6.4).
pub const FLAG_AUTH: u8 = 0x01;
pub const FLAG_PRIV: u8 = 0x02;
pub const FLAG_REPORTABLE: u8 = 0x04;

/// The largest message this end takes (`msgMaxSize`).
pub const MAX_MESSAGE: i32 = 65_507;

/// What to put in a v3 message's header and security parameters.
#[derive(Debug, Clone)]
pub struct V3Header<'a> {
    pub msg_id: i32,
    /// `FLAG_REPORTABLE` for a confirmed PDU (inform, get), never for a
    /// trap, response or report; auth and privacy follow from `user`.
    pub reportable: bool,
    /// The authoritative engine: the sender's for a trap, the receiver's
    /// for an inform or a request.
    pub engine_id: &'a [u8],
    pub engine_boots: u32,
    pub engine_time: u32,
    /// The user and their keys for that engine; `None` for discovery's
    /// empty user.
    pub user: Option<&'a LocalizedUser>,
    pub context_engine_id: &'a [u8],
    pub context_name: &'a [u8],
    /// The 64-bit salt for privacy, one never used before by this sender.
    pub salt: u64,
}

fn oid(arcs: &[u32]) -> Result<ObjectIdentifier, SnmpError> {
    ObjectIdentifier::new(arcs.to_vec())
        .ok_or_else(|| SnmpError::Encode(format!("bad OID {arcs:?}")))
}

fn to_wire_value(value: &Value) -> Result<v2::VarBindValue, SnmpError> {
    use v2::VarBindValue as W;
    Ok(match value {
        Value::Integer(n) => W::Value(ObjectSyntax::Simple(SimpleSyntax::Integer(Integer::from(
            *n,
        )))),
        Value::OctetString(bytes) => W::Value(ObjectSyntax::Simple(SimpleSyntax::String(
            OctetString::from(bytes.clone()),
        ))),
        Value::Oid(arcs) => W::Value(ObjectSyntax::Simple(SimpleSyntax::ObjectId(oid(arcs)?))),
        Value::IpAddress(ip) => W::Value(ObjectSyntax::ApplicationWide(
            ApplicationSyntax::Address(IpAddress(rasn::types::FixedOctetString::from(*ip))),
        )),
        Value::Counter32(n) => W::Value(ObjectSyntax::ApplicationWide(ApplicationSyntax::Counter(
            Counter(*n),
        ))),
        Value::Gauge32(n) => W::Value(ObjectSyntax::ApplicationWide(ApplicationSyntax::Unsigned(
            Gauge(*n),
        ))),
        Value::TimeTicks(n) => W::Value(ObjectSyntax::ApplicationWide(ApplicationSyntax::Ticks(
            TimeTicks(*n),
        ))),
        Value::Counter64(n) => W::Value(ObjectSyntax::ApplicationWide(
            ApplicationSyntax::BigCounter(Counter64(*n)),
        )),
        Value::Null => W::Unspecified,
        Value::NoSuchObject => W::NoSuchObject,
        Value::NoSuchInstance => W::NoSuchInstance,
        Value::EndOfMibView => W::EndOfMibView,
    })
}

fn from_wire_value(value: &v2::VarBindValue) -> Result<Value, SnmpError> {
    use v2::VarBindValue as W;
    Ok(match value {
        W::Value(ObjectSyntax::Simple(SimpleSyntax::Integer(n))) => Value::Integer(
            i64::try_from(n).map_err(|_| SnmpError::Decode("an integer out of range".into()))?,
        ),
        W::Value(ObjectSyntax::Simple(SimpleSyntax::String(s))) => Value::OctetString(s.to_vec()),
        W::Value(ObjectSyntax::Simple(SimpleSyntax::ObjectId(o))) => Value::Oid(o.to_vec()),
        W::Value(ObjectSyntax::ApplicationWide(a)) => match a {
            ApplicationSyntax::Address(ip) => {
                let bytes: &[u8] = ip.0.as_ref();
                let mut out = [0u8; 4];
                out.copy_from_slice(&bytes[..4]);
                Value::IpAddress(out)
            }
            ApplicationSyntax::Counter(c) => Value::Counter32(c.0),
            ApplicationSyntax::Ticks(t) => Value::TimeTicks(t.0),
            ApplicationSyntax::Arbitrary(o) => Value::OctetString(o.as_ref().to_vec()),
            ApplicationSyntax::BigCounter(c) => Value::Counter64(c.0),
            ApplicationSyntax::Unsigned(g) => Value::Gauge32(g.0),
        },
        W::Unspecified => Value::Null,
        W::NoSuchObject => Value::NoSuchObject,
        W::NoSuchInstance => Value::NoSuchInstance,
        W::EndOfMibView => Value::EndOfMibView,
    })
}

fn to_wire_pdu(pdu: &Pdu) -> Result<v2::Pdus, SnmpError> {
    let variable_bindings = pdu
        .varbinds
        .iter()
        .map(|v| {
            Ok(v2::VarBind {
                name: oid(&v.oid)?,
                value: to_wire_value(&v.value)?,
            })
        })
        .collect::<Result<Vec<_>, SnmpError>>()?;
    let inner = v2::Pdu {
        request_id: pdu.request_id,
        error_status: pdu.error_status,
        error_index: pdu.error_index,
        variable_bindings,
    };
    Ok(match pdu.kind {
        PduKind::Get => v2::Pdus::GetRequest(v2::GetRequest(inner)),
        PduKind::GetNext => v2::Pdus::GetNextRequest(v2::GetNextRequest(inner)),
        PduKind::GetBulk => v2::Pdus::GetBulkRequest(v2::GetBulkRequest(v2::BulkPdu {
            request_id: inner.request_id,
            non_repeaters: inner.error_status,
            max_repetitions: inner.error_index,
            variable_bindings: inner.variable_bindings,
        })),
        PduKind::Set => v2::Pdus::SetRequest(v2::SetRequest(inner)),
        PduKind::Response => v2::Pdus::Response(v2::Response(inner)),
        PduKind::Trap => v2::Pdus::Trap(v2::Trap(inner)),
        PduKind::Inform => v2::Pdus::InformRequest(v2::InformRequest(inner)),
        PduKind::Report => v2::Pdus::Report(v2::Report(inner)),
    })
}

fn from_wire_pdu(pdus: &v2::Pdus) -> Result<Pdu, SnmpError> {
    let bulk;
    let (kind, inner) = match pdus {
        v2::Pdus::GetRequest(p) => (PduKind::Get, &p.0),
        v2::Pdus::GetNextRequest(p) => (PduKind::GetNext, &p.0),
        v2::Pdus::SetRequest(p) => (PduKind::Set, &p.0),
        v2::Pdus::GetBulkRequest(p) => {
            bulk = v2::Pdu {
                request_id: p.0.request_id,
                error_status: p.0.non_repeaters,
                error_index: p.0.max_repetitions,
                variable_bindings: p.0.variable_bindings.clone(),
            };
            (PduKind::GetBulk, &bulk)
        }
        v2::Pdus::Response(p) => (PduKind::Response, &p.0),
        v2::Pdus::Trap(p) => (PduKind::Trap, &p.0),
        v2::Pdus::InformRequest(p) => (PduKind::Inform, &p.0),
        v2::Pdus::Report(p) => (PduKind::Report, &p.0),
    };
    let varbinds = inner
        .variable_bindings
        .iter()
        .map(|v| {
            Ok(Varbind {
                oid: v.name.to_vec(),
                value: from_wire_value(&v.value)?,
            })
        })
        .collect::<Result<Vec<_>, SnmpError>>()?;
    Ok(Pdu {
        kind,
        request_id: inner.request_id,
        error_status: inner.error_status,
        error_index: inner.error_index,
        varbinds,
    })
}

fn ber<T: rasn::Encode>(value: &T) -> Result<Vec<u8>, SnmpError> {
    rasn::ber::encode(value).map_err(|e| SnmpError::Encode(e.to_string()))
}

/// A v2c message.
pub fn encode_v2c(community: &[u8], pdu: &Pdu) -> Result<Vec<u8>, SnmpError> {
    let message = rasn_snmp::v2c::Message {
        version: Integer::from(1),
        community: OctetString::from(community.to_vec()),
        data: to_wire_pdu(pdu)?,
    };
    ber(&message)
}

/// Where `needle` first occurs in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// A v3 message under USM: the scoped PDU encrypted when the user has a
/// privacy key, and the whole message authenticated when they have an
/// authentication key.
pub fn encode_v3(header: &V3Header<'_>, pdu: &Pdu) -> Result<Vec<u8>, SnmpError> {
    let auth = header.user.and_then(|u| u.auth.as_ref());
    let privacy = header.user.and_then(|u| u.privacy.as_ref());
    let mut flags = 0u8;
    if auth.is_some() {
        flags |= FLAG_AUTH;
    }
    if privacy.is_some() {
        flags |= FLAG_PRIV;
    }
    if header.reportable {
        flags |= FLAG_REPORTABLE;
    }

    let scoped = v3::ScopedPdu {
        engine_id: OctetString::from(header.context_engine_id.to_vec()),
        name: OctetString::from(header.context_name.to_vec()),
        data: to_wire_pdu(pdu)?,
    };
    let (scoped_data, privacy_parameters) = match privacy {
        Some((protocol, key)) => {
            let salt = header.salt.to_be_bytes();
            let mut plain = ber(&scoped)?;
            protocol.encrypt(
                key,
                header.engine_boots,
                header.engine_time,
                &salt,
                &mut plain,
            );
            (
                v3::ScopedPduData::EncryptedPdu(OctetString::from(plain)),
                salt.to_vec(),
            )
        }
        None => (v3::ScopedPduData::CleartextPdu(scoped), Vec::new()),
    };

    let usm = |auth_parameters: Vec<u8>| v3::USMSecurityParameters {
        authoritative_engine_id: OctetString::from(header.engine_id.to_vec()),
        authoritative_engine_boots: Integer::from(header.engine_boots),
        authoritative_engine_time: Integer::from(header.engine_time),
        user_name: OctetString::from(
            header
                .user
                .map(|u| u.name.as_bytes().to_vec())
                .unwrap_or_default(),
        ),
        authentication_parameters: OctetString::from(auth_parameters),
        privacy_parameters: OctetString::from(privacy_parameters.clone()),
    };
    let mac_len = auth.map(|(p, _)| p.mac_len()).unwrap_or(0);
    let message = |security: Vec<u8>| v3::Message {
        version: Integer::from(3),
        global_data: v3::HeaderData {
            message_id: Integer::from(header.msg_id),
            max_size: Integer::from(MAX_MESSAGE),
            flags: OctetString::from(vec![flags]),
            security_model: Integer::from(3),
        },
        security_parameters: OctetString::from(security),
        scoped_data: scoped_data.clone(),
    };

    let Some((protocol, key)) = auth else {
        return ber(&message(ber(&usm(Vec::new()))?));
    };
    // The MAC is computed over the message with its own field zeroed
    // (RFC 3414 §6.3.1), then written into that field. A marker of the
    // same length finds where the field sits.
    let marker = vec![0xA5u8; mac_len];
    let marked = ber(&message(ber(&usm(marker.clone()))?))?;
    let at = find(&marked, &marker)
        .ok_or_else(|| SnmpError::Encode("the authentication field was not found".into()))?;
    let mut bytes = marked;
    bytes[at..at + mac_len].fill(0);
    let mac = protocol.mac(key, &bytes);
    bytes[at..at + mac_len].copy_from_slice(&mac);
    Ok(bytes)
}

/// The parts of a received v3 message's header and security parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V3Received {
    pub msg_id: i32,
    pub flags: u8,
    pub engine_id: Vec<u8>,
    pub engine_boots: u32,
    pub engine_time: u32,
    pub user_name: String,
    pub context_engine_id: Vec<u8>,
    pub context_name: Vec<u8>,
}

/// A received message.
#[derive(Debug, Clone)]
pub enum Received {
    V2c { community: Vec<u8>, pdu: Pdu },
    V3 { header: V3Received, pdu: Pdu },
}

impl Received {
    pub fn pdu(&self) -> &Pdu {
        match self {
            Received::V2c { pdu, .. } | Received::V3 { pdu, .. } => pdu,
        }
    }
}

/// The version a message says it is: 1 for v2c, 3 for v3.
pub fn version_of(bytes: &[u8]) -> Result<i64, SnmpError> {
    read_version(bytes)
}

fn read_version(bytes: &[u8]) -> Result<i64, SnmpError> {
    let bad = || SnmpError::Decode("not an SNMP message".into());
    if bytes.first() != Some(&0x30) {
        return Err(bad());
    }
    let mut at = 1usize;
    let len_byte = *bytes.get(at).ok_or_else(bad)?;
    at += 1;
    if len_byte & 0x80 != 0 {
        at += usize::from(len_byte & 0x7f);
    }
    if bytes.get(at) != Some(&0x02) {
        return Err(bad());
    }
    let n = usize::from(*bytes.get(at + 1).ok_or_else(bad)?);
    let digits = bytes.get(at + 2..at + 2 + n).ok_or_else(bad)?;
    let mut v: i64 = 0;
    for d in digits {
        v = (v << 8) | i64::from(*d);
    }
    Ok(v)
}

fn int(n: &Integer, what: &str) -> Result<i64, SnmpError> {
    i64::try_from(n).map_err(|_| SnmpError::Decode(format!("{what} out of range")))
}

/// Decode a message. A v3 message's user is looked up by `keys`, given
/// the authoritative engine id and the user name; a message whose flags
/// ask for authentication or privacy the user cannot give is refused, as
/// is one whose MAC does not verify.
pub fn decode(
    bytes: &[u8],
    keys: &dyn Fn(&[u8], &str) -> Option<LocalizedUser>,
) -> Result<Received, SnmpError> {
    match version_of(bytes)? {
        1 => {
            let message: rasn_snmp::v2c::Message<v2::Pdus> =
                rasn::ber::decode(bytes).map_err(|e| SnmpError::Decode(e.to_string()))?;
            Ok(Received::V2c {
                community: message.community.to_vec(),
                pdu: from_wire_pdu(&message.data)?,
            })
        }
        3 => decode_v3(bytes, keys),
        v => Err(SnmpError::Decode(format!("SNMP version {v} is not taken"))),
    }
}

fn decode_v3(
    bytes: &[u8],
    keys: &dyn Fn(&[u8], &str) -> Option<LocalizedUser>,
) -> Result<Received, SnmpError> {
    let message: v3::Message =
        rasn::ber::decode(bytes).map_err(|e| SnmpError::Decode(e.to_string()))?;
    if int(&message.global_data.security_model, "security model")? != 3 {
        return Err(SnmpError::Decode("not the USM security model".into()));
    }
    let flags = *message
        .global_data
        .flags
        .first()
        .ok_or_else(|| SnmpError::Decode("no msgFlags".into()))?;
    let usm: v3::USMSecurityParameters = rasn::ber::decode(&message.security_parameters)
        .map_err(|e| SnmpError::Decode(format!("USM parameters: {e}")))?;
    let engine_id = usm.authoritative_engine_id.to_vec();
    let user_name = String::from_utf8_lossy(&usm.user_name).to_string();
    let engine_boots = int(&usm.authoritative_engine_boots, "engine boots")? as u32;
    let engine_time = int(&usm.authoritative_engine_time, "engine time")? as u32;

    let user = if flags & (FLAG_AUTH | FLAG_PRIV) != 0 {
        Some(
            keys(&engine_id, &user_name)
                .ok_or_else(|| SnmpError::UnknownUser(user_name.clone()))?,
        )
    } else {
        None
    };

    if flags & FLAG_AUTH != 0 {
        let (protocol, key) = user
            .as_ref()
            .and_then(|u| u.auth.as_ref())
            .ok_or_else(|| SnmpError::Auth(format!("{user_name} has no authentication key")))?;
        let received = usm.authentication_parameters.to_vec();
        if received.len() != protocol.mac_len() {
            return Err(SnmpError::Auth("the MAC is the wrong length".into()));
        }
        let at = find(bytes, &received)
            .ok_or_else(|| SnmpError::Auth("the MAC was not found".into()))?;
        let mut zeroed = bytes.to_vec();
        zeroed[at..at + received.len()].fill(0);
        if protocol.mac(key, &zeroed) != received {
            return Err(SnmpError::Auth(format!(
                "the MAC from {user_name} does not verify"
            )));
        }
    }

    let scoped = match &message.scoped_data {
        v3::ScopedPduData::CleartextPdu(scoped) => {
            if flags & FLAG_PRIV != 0 {
                return Err(SnmpError::Decode(
                    "privacy asked and the PDU is in clear".into(),
                ));
            }
            scoped.clone()
        }
        v3::ScopedPduData::EncryptedPdu(cipher) => {
            let (protocol, key) = user
                .as_ref()
                .and_then(|u| u.privacy.as_ref())
                .ok_or_else(|| SnmpError::Auth(format!("{user_name} has no privacy key")))?;
            let mut plain = cipher.to_vec();
            protocol.decrypt(
                key,
                engine_boots,
                engine_time,
                &usm.privacy_parameters,
                &mut plain,
            )?;
            // BER may leave padding after the SEQUENCE: decode it alone.
            let end = sequence_end(&plain)
                .ok_or_else(|| SnmpError::Decode("the decrypted PDU is not a SEQUENCE".into()))?;
            rasn::ber::decode(&plain[..end])
                .map_err(|e| SnmpError::Decode(format!("the decrypted PDU: {e}")))?
        }
    };
    Ok(Received::V3 {
        header: V3Received {
            msg_id: int(&message.global_data.message_id, "msgID")? as i32,
            flags,
            engine_id,
            engine_boots,
            engine_time,
            user_name,
            context_engine_id: scoped.engine_id.to_vec(),
            context_name: scoped.name.to_vec(),
        },
        pdu: from_wire_pdu(&scoped.data)?,
    })
}

/// A v3 message's header and security parameters read without verifying
/// or decrypting anything, with its PDU when it is in clear: what an agent
/// needs to answer a discovery or say why it refuses (RFC 3414 §3.2).
#[derive(Debug, Clone)]
pub struct V3Peek {
    pub header: V3Received,
    /// `msgMaxSize`: the largest message the sender takes.
    pub max_size: i32,
    pub clear_pdu: Option<Pdu>,
}

/// Read a v3 message's header (see [`V3Peek`]).
pub fn peek_v3(bytes: &[u8]) -> Result<V3Peek, SnmpError> {
    let message: v3::Message =
        rasn::ber::decode(bytes).map_err(|e| SnmpError::Decode(e.to_string()))?;
    if int(&message.global_data.security_model, "security model")? != 3 {
        return Err(SnmpError::Decode("not the USM security model".into()));
    }
    let flags = *message
        .global_data
        .flags
        .first()
        .ok_or_else(|| SnmpError::Decode("no msgFlags".into()))?;
    let usm: v3::USMSecurityParameters = rasn::ber::decode(&message.security_parameters)
        .map_err(|e| SnmpError::Decode(format!("USM parameters: {e}")))?;
    let (context_engine_id, context_name, clear_pdu) = match &message.scoped_data {
        v3::ScopedPduData::CleartextPdu(scoped) => (
            scoped.engine_id.to_vec(),
            scoped.name.to_vec(),
            Some(from_wire_pdu(&scoped.data)?),
        ),
        v3::ScopedPduData::EncryptedPdu(_) => (Vec::new(), Vec::new(), None),
    };
    Ok(V3Peek {
        header: V3Received {
            msg_id: int(&message.global_data.message_id, "msgID")? as i32,
            flags,
            engine_id: usm.authoritative_engine_id.to_vec(),
            engine_boots: int(&usm.authoritative_engine_boots, "engine boots")? as u32,
            engine_time: int(&usm.authoritative_engine_time, "engine time")? as u32,
            user_name: String::from_utf8_lossy(&usm.user_name).to_string(),
            context_engine_id,
            context_name,
        },
        max_size: int(&message.global_data.max_size, "msgMaxSize")?
            .clamp(484, i64::from(MAX_MESSAGE)) as i32,
        clear_pdu,
    })
}

/// The length of the BER SEQUENCE at the start of `bytes`, its header
/// included.
fn sequence_end(bytes: &[u8]) -> Option<usize> {
    if bytes.first()? != &0x30 {
        return None;
    }
    let first = *bytes.get(1)?;
    let (len, header) = if first & 0x80 == 0 {
        (usize::from(first), 2)
    } else {
        let n = usize::from(first & 0x7f);
        let mut len = 0usize;
        for b in bytes.get(2..2 + n)? {
            len = (len << 8) | usize::from(*b);
        }
        (len, 2 + n)
    };
    let end = header + len;
    (end <= bytes.len()).then_some(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usm::{AuthProtocol, PrivProtocol, UsmUser};

    fn trap() -> Pdu {
        Pdu::new(
            PduKind::Trap,
            7,
            vec![
                Varbind::new(&[1, 3, 6, 1, 2, 1, 1, 3, 0], Value::TimeTicks(42)),
                Varbind::new(
                    &[1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0],
                    Value::Oid(vec![1, 3, 6, 1, 4, 1, 68132, 1, 0, 1]),
                ),
                Varbind::new(&[1, 3, 6, 1, 4, 1, 68132, 1, 1, 1, 1], Value::text("hello")),
                Varbind::new(
                    &[1, 3, 6, 1, 4, 1, 68132, 1, 1, 1, 2],
                    Value::Counter64(1 << 40),
                ),
            ],
        )
    }

    #[test]
    fn a_v2c_trap_comes_back_as_it_went() {
        let bytes = encode_v2c(b"public", &trap()).unwrap();
        match decode(&bytes, &|_, _| None).unwrap() {
            Received::V2c { community, pdu } => {
                assert_eq!(community, b"public");
                assert_eq!(pdu, trap());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_v3_trap_comes_back_under_every_algorithm_and_a_wrong_key_is_refused() {
        let engine = crate::engine::engine_id_text("test");
        for auth in AuthProtocol::ALL {
            for privacy in [
                None,
                Some(PrivProtocol::Aes128),
                Some(PrivProtocol::Aes192),
                Some(PrivProtocol::Aes256),
            ] {
                let user =
                    UsmUser::new("ops", auth, "authpass1", privacy.map(|p| (p, "privpass1")))
                        .unwrap();
                let localized = user.localized(&engine);
                let header = V3Header {
                    msg_id: 99,
                    reportable: false,
                    engine_id: &engine,
                    engine_boots: 3,
                    engine_time: 1234,
                    user: Some(&localized),
                    context_engine_id: &engine,
                    context_name: b"",
                    salt: 5,
                };
                let bytes = encode_v3(&header, &trap()).unwrap();
                let back = decode(&bytes, &|e, n| (n == "ops").then(|| user.localized(e))).unwrap();
                assert_eq!(back.pdu(), &trap(), "{auth:?} {privacy:?}");
                let wrong =
                    UsmUser::new("ops", auth, "authpass2", privacy.map(|p| (p, "privpass1")))
                        .unwrap();
                assert!(
                    decode(&bytes, &|e, _| Some(wrong.localized(e))).is_err(),
                    "{auth:?} {privacy:?} took a wrong key"
                );
            }
        }
    }
}
