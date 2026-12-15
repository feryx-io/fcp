//! Sending a notification to a manager: a trap, or an inform it answers.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::sync::Mutex;

use crate::engine::LocalEngine;
use crate::message::{self, Pdu, PduKind, Received, V3Header, Value, Varbind};
use crate::usm::UsmUser;
use crate::SnmpError;

/// `sysUpTime.0`.
pub const SYS_UP_TIME: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 3, 0];
/// `snmpTrapOID.0`.
pub const SNMP_TRAP_OID: &[u32] = &[1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0];
/// `usmStatsNotInTimeWindows.0`: a report that the message's boots or
/// time are not the receiver's.
pub const USM_NOT_IN_TIME_WINDOW: &[u32] = &[1, 3, 6, 1, 6, 3, 15, 1, 1, 2, 0];
/// `usmStatsUnknownEngineIDs.0`: discovery's answer.
pub const USM_UNKNOWN_ENGINE_IDS: &[u32] = &[1, 3, 6, 1, 6, 3, 15, 1, 1, 4, 0];

/// How a destination is spoken to.
#[derive(Debug, Clone)]
pub enum Security {
    /// SNMPv2c with this community.
    Community(String),
    /// SNMPv3 as this user.
    Usm(UsmUser),
}

/// A manager to send to.
#[derive(Debug, Clone)]
pub struct Destination {
    pub address: SocketAddr,
    pub security: Security,
    /// Send an inform and wait for its answer, instead of a trap.
    pub inform: bool,
    /// How long to wait for an inform's answer, each try.
    pub timeout: Duration,
    /// How many times an unanswered inform is sent again.
    pub retries: u32,
}

impl Destination {
    pub fn trap(address: SocketAddr, security: Security) -> Self {
        Self {
            address,
            security,
            inform: false,
            timeout: Duration::from_secs(5),
            retries: 3,
        }
    }

    pub fn inform(address: SocketAddr, security: Security) -> Self {
        Self {
            inform: true,
            ..Self::trap(address, security)
        }
    }
}

/// A notification: what it is (`snmpTrapOID.0`) and its varbinds, which
/// follow `sysUpTime.0` and `snmpTrapOID.0` on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub trap_oid: Vec<u32>,
    pub varbinds: Vec<Varbind>,
}

/// What became of a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A trap, sent; nothing comes back.
    Sent,
    /// An inform, answered, after this many sends.
    Acknowledged { attempts: u32 },
}

/// A receiver's engine as discovered for informs, and when its time was
/// read, so the time sent can run on from it.
#[derive(Debug, Clone)]
struct RemoteEngine {
    id: Vec<u8>,
    boots: u32,
    time: u32,
    read_at: Instant,
}

impl RemoteEngine {
    fn time_now(&self) -> u32 {
        self.time
            .saturating_add(self.read_at.elapsed().as_secs().min(u64::from(u32::MAX)) as u32)
    }
}

/// Sends notifications from this process's engine.
pub struct TrapSender {
    engine: Arc<LocalEngine>,
    socket: UdpSocket,
    request_ids: AtomicI32,
    salt: AtomicU64,
    /// Informs' receivers, by address.
    remotes: Mutex<HashMap<SocketAddr, RemoteEngine>>,
}

impl TrapSender {
    /// A sender on an unbound port of `bind` (`0.0.0.0:0` or `[::]:0`).
    pub async fn new(engine: Arc<LocalEngine>, bind: SocketAddr) -> Result<Self, SnmpError> {
        let socket = UdpSocket::bind(bind).await.map_err(SnmpError::Io)?;
        Ok(Self {
            engine,
            socket,
            request_ids: AtomicI32::new(rand::random::<i32>() & 0x3fff_ffff),
            salt: AtomicU64::new(rand::random()),
            remotes: Mutex::new(HashMap::new()),
        })
    }

    pub fn engine(&self) -> &LocalEngine {
        &self.engine
    }

    fn next_request_id(&self) -> i32 {
        self.request_ids.fetch_add(1, Ordering::Relaxed) & 0x7fff_ffff
    }

    fn next_salt(&self) -> u64 {
        self.salt.fetch_add(1, Ordering::Relaxed)
    }

    fn varbinds(&self, notification: &Notification) -> Vec<Varbind> {
        let mut all = Vec::with_capacity(notification.varbinds.len() + 2);
        all.push(Varbind::new(
            SYS_UP_TIME,
            Value::TimeTicks(self.engine.uptime_ticks()),
        ));
        all.push(Varbind::new(
            SNMP_TRAP_OID,
            Value::Oid(notification.trap_oid.clone()),
        ));
        all.extend(notification.varbinds.iter().cloned());
        all
    }

    /// Send `notification` to `destination`: a trap at once, or an inform
    /// sent until it is answered or its tries run out.
    pub async fn send(
        &self,
        destination: &Destination,
        notification: &Notification,
    ) -> Result<Outcome, SnmpError> {
        let kind = if destination.inform {
            PduKind::Inform
        } else {
            PduKind::Trap
        };
        let pdu = Pdu::new(kind, self.next_request_id(), self.varbinds(notification));
        if !destination.inform {
            let bytes = self.encode_trap(destination, &pdu).await?;
            self.socket
                .send_to(&bytes, destination.address)
                .await
                .map_err(SnmpError::Io)?;
            return Ok(Outcome::Sent);
        }
        self.inform(destination, pdu).await
    }

    async fn encode_trap(
        &self,
        destination: &Destination,
        pdu: &Pdu,
    ) -> Result<Vec<u8>, SnmpError> {
        match &destination.security {
            Security::Community(community) => message::encode_v2c(community.as_bytes(), pdu),
            Security::Usm(user) => {
                // Localizing is one hash: done per message, never cached
                // by name, so two users of one name never share keys.
                let localized = user.localized(self.engine.id());
                let header = V3Header {
                    msg_id: self.next_request_id(),
                    reportable: false,
                    engine_id: self.engine.id(),
                    engine_boots: self.engine.boots(),
                    engine_time: self.engine.time(),
                    user: Some(&localized),
                    context_engine_id: self.engine.id(),
                    context_name: b"",
                    salt: self.next_salt(),
                };
                message::encode_v3(&header, pdu)
            }
        }
    }

    /// One exchange on a socket of its own, so concurrent informs never
    /// read each other's answers.
    async fn exchange(
        &self,
        to: SocketAddr,
        bytes: &[u8],
        timeout: Duration,
        accept: &(dyn Fn(&[u8]) -> Option<Received> + Sync),
    ) -> Result<Option<Received>, SnmpError> {
        let bind: SocketAddr = if to.is_ipv4() {
            "0.0.0.0:0".parse().expect("address")
        } else {
            "[::]:0".parse().expect("address")
        };
        let socket = UdpSocket::bind(bind).await.map_err(SnmpError::Io)?;
        socket.send_to(bytes, to).await.map_err(SnmpError::Io)?;
        let deadline = tokio::time::Instant::now() + timeout;
        let mut buf = vec![0u8; 65_536];
        loop {
            let read = tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await;
            let Ok(read) = read else { return Ok(None) };
            let (n, from) = read.map_err(SnmpError::Io)?;
            if from.ip() != to.ip() {
                continue;
            }
            if let Some(received) = accept(&buf[..n]) {
                return Ok(Some(received));
            }
        }
    }

    /// RFC 3414 §4: ask the receiver for its engine with an empty,
    /// unauthenticated request; its report names the engine, boots and
    /// time.
    async fn discover(&self, destination: &Destination) -> Result<RemoteEngine, SnmpError> {
        let msg_id = self.next_request_id();
        let probe = Pdu::new(PduKind::Get, self.next_request_id(), Vec::new());
        let header = V3Header {
            msg_id,
            reportable: true,
            engine_id: b"",
            engine_boots: 0,
            engine_time: 0,
            user: None,
            context_engine_id: b"",
            context_name: b"",
            salt: 0,
        };
        let bytes = message::encode_v3(&header, &probe)?;
        for _ in 0..=destination.retries {
            let answer = self
                .exchange(destination.address, &bytes, destination.timeout, &|b| {
                    match message::decode(b, &|_, _| None) {
                        Ok(r @ Received::V3 { .. }) if r.pdu().kind == PduKind::Report => {
                            match &r {
                                Received::V3 { header, .. } if header.msg_id == msg_id => Some(r),
                                _ => None,
                            }
                        }
                        _ => None,
                    }
                })
                .await?;
            if let Some(Received::V3 { header, .. }) = answer {
                if header.engine_id.is_empty() {
                    return Err(SnmpError::Protocol(
                        "discovery's report named no engine".into(),
                    ));
                }
                return Ok(RemoteEngine {
                    id: header.engine_id,
                    boots: header.engine_boots,
                    time: header.engine_time,
                    read_at: Instant::now(),
                });
            }
        }
        Err(SnmpError::Unanswered(destination.address))
    }

    async fn inform(&self, destination: &Destination, pdu: Pdu) -> Result<Outcome, SnmpError> {
        let request_id = pdu.request_id;
        match &destination.security {
            Security::Community(community) => {
                let bytes = message::encode_v2c(community.as_bytes(), &pdu)?;
                for attempt in 1..=destination.retries + 1 {
                    let answer = self
                        .exchange(destination.address, &bytes, destination.timeout, &|b| {
                            match message::decode(b, &|_, _| None) {
                                Ok(r @ Received::V2c { .. })
                                    if r.pdu().kind == PduKind::Response
                                        && r.pdu().request_id == request_id =>
                                {
                                    Some(r)
                                }
                                _ => None,
                            }
                        })
                        .await?;
                    if answer.is_some() {
                        return Ok(Outcome::Acknowledged { attempts: attempt });
                    }
                }
                Err(SnmpError::Unanswered(destination.address))
            }
            Security::Usm(user) => self.inform_v3(destination, user, pdu).await,
        }
    }

    async fn inform_v3(
        &self,
        destination: &Destination,
        user: &UsmUser,
        pdu: Pdu,
    ) -> Result<Outcome, SnmpError> {
        let request_id = pdu.request_id;
        let mut attempts = 0u32;
        let mut corrected = false;
        let mut rediscovered = false;
        while attempts <= destination.retries {
            let remote = {
                let known = self.remotes.lock().await.get(&destination.address).cloned();
                match known {
                    Some(remote) => remote,
                    None => {
                        let remote = self.discover(destination).await?;
                        self.remotes
                            .lock()
                            .await
                            .insert(destination.address, remote.clone());
                        remote
                    }
                }
            };
            let localized = user.localized(&remote.id);
            let msg_id = self.next_request_id();
            let header = V3Header {
                msg_id,
                reportable: true,
                engine_id: &remote.id,
                engine_boots: remote.boots,
                engine_time: remote.time_now(),
                user: Some(&localized),
                context_engine_id: self.engine.id(),
                context_name: b"",
                salt: self.next_salt(),
            };
            let bytes = message::encode_v3(&header, &pdu)?;
            attempts += 1;
            let keys = |engine: &[u8], name: &str| {
                (name == user.name && engine == remote.id.as_slice()).then(|| localized.clone())
            };
            let answer = self
                .exchange(destination.address, &bytes, destination.timeout, &|b| {
                    match message::decode(b, &keys) {
                        Ok(r @ Received::V3 { .. }) => match &r {
                            Received::V3 { header, pdu }
                                if header.msg_id == msg_id
                                    && (pdu.kind == PduKind::Report
                                        || (pdu.kind == PduKind::Response
                                            && pdu.request_id == request_id)) =>
                            {
                                Some(r)
                            }
                            _ => None,
                        },
                        _ => None,
                    }
                })
                .await?;
            match answer {
                Some(Received::V3 { pdu: answer, .. }) if answer.kind == PduKind::Response => {
                    return Ok(Outcome::Acknowledged { attempts });
                }
                Some(Received::V3 {
                    header,
                    pdu: report,
                }) => {
                    // A report. Out of the time window: take the
                    // receiver's boots and time and send again at once.
                    // An engine it does not know (it was replaced):
                    // discover again and send again at once. Each once.
                    // Anything else (wrong digest, unknown user) is final.
                    let mut remotes = self.remotes.lock().await;
                    if report.value(USM_NOT_IN_TIME_WINDOW).is_some()
                        && !corrected
                        && header.engine_id == remote.id
                    {
                        corrected = true;
                        attempts -= 1;
                        remotes.insert(
                            destination.address,
                            RemoteEngine {
                                id: header.engine_id,
                                boots: header.engine_boots,
                                time: header.engine_time,
                                read_at: Instant::now(),
                            },
                        );
                    } else if report.value(USM_UNKNOWN_ENGINE_IDS).is_some() && !rediscovered {
                        rediscovered = true;
                        attempts -= 1;
                        remotes.remove(&destination.address);
                    } else {
                        remotes.remove(&destination.address);
                        return Err(SnmpError::Protocol(format!(
                            "the manager reported {}",
                            report
                                .varbinds
                                .first()
                                .map(|v| report_name(&v.oid))
                                .unwrap_or("nothing")
                        )));
                    }
                }
                Some(Received::V2c { .. }) => unreachable!("only v3 is accepted"),
                // Unanswered: send again to the same engine. A receiver
                // that restarted answers with a report, handled above.
                None => {}
            }
        }
        Err(SnmpError::Unanswered(destination.address))
    }
}

/// The name of a USM report's counter (RFC 3414 §5), for errors.
fn report_name(oid: &[u32]) -> &'static str {
    match oid {
        [1, 3, 6, 1, 6, 3, 15, 1, 1, 1, 0] => "usmStatsUnsupportedSecLevels",
        [1, 3, 6, 1, 6, 3, 15, 1, 1, 2, 0] => "usmStatsNotInTimeWindows",
        [1, 3, 6, 1, 6, 3, 15, 1, 1, 3, 0] => "usmStatsUnknownUserNames",
        [1, 3, 6, 1, 6, 3, 15, 1, 1, 4, 0] => "usmStatsUnknownEngineIDs",
        [1, 3, 6, 1, 6, 3, 15, 1, 1, 5, 0] => "usmStatsWrongDigests",
        [1, 3, 6, 1, 6, 3, 15, 1, 1, 6, 0] => "usmStatsDecryptionErrors",
        _ => "an unknown report",
    }
}
