//! SNMP for FCP (`docs/SNMP.md`): traps and informs, v2c and v3 with the
//! User-based Security Model, from this process's own engine.
//!
//! Phase N0 found `snmp2` cannot build a trap from outside its crate (its
//! PDU type has no public constructor, its encoder is crate-private and
//! its v3 builder always sets the reportable flag a trap must not carry),
//! so messages are encoded here on `rasn-snmp`'s ASN.1 types and USM is
//! RustCrypto's HMAC, SHA and AES.

pub mod agent;
pub mod catalog;
pub mod destination;
pub mod engine;
pub mod events;
pub mod filter;
pub mod message;
pub mod mib;
pub mod node;
pub mod notify;
pub mod sender;
pub mod tables;
pub mod usm;

pub use agent::{Agent, AgentConfig, Mib, MibSource, SystemInfo};
pub use engine::{engine_id_text, LocalEngine, PEN, PEN_IS_PLACEHOLDER};
pub use message::{Pdu, PduKind, Received, Value, Varbind};
pub use node::NodeTraps;
pub use sender::{Destination, Notification, Outcome, Security, TrapSender};
pub use usm::{AuthProtocol, PrivProtocol, UsmUser};

/// The enterprise arc, `1.3.6.1.4.1.<PEN>`.
pub fn enterprise() -> Vec<u32> {
    vec![1, 3, 6, 1, 4, 1, PEN]
}

/// `fcpMIB`, `enterprise.1`.
pub fn fcp_mib() -> Vec<u32> {
    let mut oid = enterprise();
    oid.push(1);
    oid
}

/// `fcpTestTrap`: what a destination's Send test trap sends.
pub fn test_trap_oid() -> Vec<u32> {
    catalog::trap("fcpTestTrap").expect("in the catalog").oid()
}

/// `fcpText.0`: one line a person can read.
pub fn text_oid() -> Vec<u32> {
    catalog::object_oid("fcpText").expect("in the catalog")
}

#[derive(Debug, thiserror::Error)]
pub enum SnmpError {
    #[error("encoding: {0}")]
    Encode(String),
    #[error("decoding: {0}")]
    Decode(String),
    #[error("authentication: {0}")]
    Auth(String),
    #[error("unknown user {0}")]
    UnknownUser(String),
    #[error("configuration: {0}")]
    Config(String),
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("{0} did not answer")]
    Unanswered(std::net::SocketAddr),
    #[error("socket: {0}")]
    Io(std::io::Error),
}
