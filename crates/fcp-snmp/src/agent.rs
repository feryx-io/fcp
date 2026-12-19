//! The read-only agent (`docs/SNMP.md` §2.7, N5): what a manager polls.
//!
//! It answers Get, GetNext and GetBulk over UDP, in SNMPv2c with a read
//! community or SNMPv3 under USM as the authoritative engine (RFC 3414
//! §3.2: discovery, the time window, and a Report for each reason a request
//! is refused). There is no Set: one is answered `notWritable`.
//!
//! What it serves is the process's own [`Mib`] from a [`MibSource`], beside
//! what the agent keeps itself:
//!
//! - SNMPv2-MIB's `system` group and its `snmp` counters;
//! - SNMP-FRAMEWORK-MIB's `snmpEngine`;
//! - SNMP-USER-BASED-SM-MIB's `usmStats`.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::ops::Bound;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tracing::{debug, warn};

use crate::message::{
    decode, encode_v2c, encode_v3, peek_v3, version_of, Pdu, PduKind, Received, V3Header, Value,
    Varbind, FLAG_AUTH, FLAG_PRIV, FLAG_REPORTABLE, MAX_MESSAGE,
};
use crate::usm::{LocalizedUser, UsmUser};
use crate::{LocalEngine, SnmpError};

/// What a process serves: OID to value, kept in order.
pub type Mib = BTreeMap<Vec<u32>, Value>;

/// Where the process's [`Mib`] comes from. Called at most once a second
/// (a walk is many requests); it must not block.
pub type MibSource = Arc<dyn Fn() -> Mib + Send + Sync>;

/// How long a [`MibSource`]'s answer is used.
const MIB_FOR: Duration = Duration::from_secs(1);

/// RFC 3414 §3.2 step 7: a message more than this many seconds from the
/// engine's time is outside its window.
const TIME_WINDOW: u32 = 150;

/// The most varbinds a GetBulk answers with, whatever it asks.
const MAX_BULK_VARBINDS: usize = 2048;

/// `system` (1.3.6.1.2.1.1), as SNMPv2-MIB names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemInfo {
    /// `sysDescr`: what this is (`FCP registrar 0.25.835`).
    pub descr: String,
    /// `sysObjectID`: the kind's OID under the enterprise arc.
    pub object_id: Vec<u32>,
    /// `sysName`: the node id.
    pub name: String,
    pub contact: String,
    pub location: String,
}

/// Who may read, and what `system` says. Changed live with
/// [`Agent::configure`].
#[derive(Debug, Clone, Default)]
pub struct AgentConfig {
    /// The SNMPv2c read community; `None` takes no v2c.
    pub community: Option<String>,
    /// The SNMPv3 users. A request is taken at the user's own level only.
    pub users: Vec<UsmUser>,
    pub system: SystemInfo,
}

/// What the agent counts (SNMPv2-MIB's `snmp` group and `usmStats`).
#[derive(Debug, Default)]
struct Counters {
    in_pkts: AtomicU32,
    bad_versions: AtomicU32,
    bad_community_names: AtomicU32,
    asn_parse_errs: AtomicU32,
    silent_drops: AtomicU32,
    unsupported_sec_levels: AtomicU32,
    not_in_time_windows: AtomicU32,
    unknown_user_names: AtomicU32,
    unknown_engine_ids: AtomicU32,
    wrong_digests: AtomicU32,
    decryption_errors: AtomicU32,
}

fn bump(c: &AtomicU32) -> u32 {
    c.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

const SYSTEM: [u32; 7] = [1, 3, 6, 1, 2, 1, 1];
const SNMP: [u32; 7] = [1, 3, 6, 1, 2, 1, 11];
const SNMP_ENGINE: [u32; 9] = [1, 3, 6, 1, 6, 3, 10, 2, 1];
const USM_STATS: [u32; 10] = [1, 3, 6, 1, 6, 3, 15, 1, 1, 0];

fn under(base: &[u32], tail: &[u32]) -> Vec<u32> {
    let mut oid = base.to_vec();
    oid.extend_from_slice(tail);
    oid
}

fn usm_stat(n: u32) -> Vec<u32> {
    let mut oid = USM_STATS[..9].to_vec();
    oid.push(n);
    oid.push(0);
    oid
}

/// `usmStatsUnsupportedSecLevels` … `usmStatsDecryptionErrors`.
const UNSUPPORTED_SEC_LEVELS: u32 = 1;
const NOT_IN_TIME_WINDOWS: u32 = 2;
const UNKNOWN_USER_NAMES: u32 = 3;
const UNKNOWN_ENGINE_IDS: u32 = 4;
const WRONG_DIGESTS: u32 = 5;
const DECRYPTION_ERRORS: u32 = 6;

/// `notWritable` (RFC 3416 §3).
const NOT_WRITABLE: u32 = 17;

struct Keys {
    community: Option<Vec<u8>>,
    users: HashMap<String, LocalizedUser>,
    system: SystemInfo,
}

struct Inner {
    engine: Arc<LocalEngine>,
    keys: RwLock<Keys>,
    source: RwLock<MibSource>,
    counters: Counters,
    cached: Mutex<Option<(Instant, Arc<Mib>)>>,
    salt: AtomicU64,
}

/// The agent on its socket. Dropped, it stops.
pub struct Agent {
    inner: Arc<Inner>,
    local: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("local", &self.local)
            .finish_non_exhaustive()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Agent {
    /// Listen on `bind`, answering from `engine` with `config` and
    /// `source`.
    pub async fn bind(
        bind: SocketAddr,
        engine: Arc<LocalEngine>,
        config: AgentConfig,
        source: MibSource,
    ) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(bind).await?;
        let local = socket.local_addr()?;
        let inner = Arc::new(Inner::new(engine, config, source));
        let task = tokio::spawn(serve(socket, Arc::clone(&inner)));
        Ok(Self { inner, local, task })
    }

    /// Where it listens.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Who may read and what `system` says, from now.
    pub fn configure(&self, config: AgentConfig) {
        self.inner.configure(config);
    }

    /// Serve `source` from now.
    pub fn set_source(&self, source: MibSource) {
        *self.inner.source.write().unwrap_or_else(|e| e.into_inner()) = source;
        *self.inner.cached.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

async fn serve(socket: UdpSocket, inner: Arc<Inner>) {
    let mut buf = vec![0u8; 65_535];
    loop {
        let (n, from) = match socket.recv_from(&mut buf).await {
            Ok(got) => got,
            Err(e) => {
                // An ICMP error from an earlier answer, on some systems.
                debug!(error = %e, "SNMP agent: a receive failed");
                continue;
            }
        };
        if let Some(answer) = inner.handle(&buf[..n]) {
            if let Err(e) = socket.send_to(&answer, from).await {
                debug!(error = %e, %from, "SNMP agent: an answer was not sent");
            }
        }
    }
}

impl Inner {
    fn new(engine: Arc<LocalEngine>, config: AgentConfig, source: MibSource) -> Self {
        let keys = Keys::of(&config, engine.id());
        Self {
            engine,
            keys: RwLock::new(keys),
            source: RwLock::new(source),
            counters: Counters::default(),
            cached: Mutex::new(None),
            salt: AtomicU64::new(rand::random()),
        }
    }

    fn configure(&self, config: AgentConfig) {
        let keys = Keys::of(&config, self.engine.id());
        *self.keys.write().unwrap_or_else(|e| e.into_inner()) = keys;
    }

    fn mib(&self) -> Arc<Mib> {
        let mut cached = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, mib)) = cached.as_ref() {
            if at.elapsed() < MIB_FOR {
                return Arc::clone(mib);
            }
        }
        let source = Arc::clone(&self.source.read().unwrap_or_else(|e| e.into_inner()));
        let mib = Arc::new(source());
        *cached = Some((Instant::now(), Arc::clone(&mib)));
        mib
    }

    /// What the agent itself serves, now.
    fn own(&self, system: &SystemInfo) -> Mib {
        let c = &self.counters;
        let n = |a: &AtomicU32| Value::Counter32(a.load(Ordering::Relaxed));
        let mut mib = Mib::new();
        let mut put = |oid: Vec<u32>, v: Value| {
            mib.insert(oid, v);
        };
        put(under(&SYSTEM, &[1, 0]), Value::text(&system.descr));
        put(
            under(&SYSTEM, &[2, 0]),
            Value::Oid(system.object_id.clone()),
        );
        put(
            under(&SYSTEM, &[3, 0]),
            Value::TimeTicks(self.engine.uptime_ticks()),
        );
        put(under(&SYSTEM, &[4, 0]), Value::text(&system.contact));
        put(under(&SYSTEM, &[5, 0]), Value::text(&system.name));
        put(under(&SYSTEM, &[6, 0]), Value::text(&system.location));
        // Applications (layer 7) and end-to-end (layer 4).
        put(under(&SYSTEM, &[7, 0]), Value::Integer(72));
        put(under(&SNMP, &[1, 0]), n(&c.in_pkts));
        put(under(&SNMP, &[3, 0]), n(&c.bad_versions));
        put(under(&SNMP, &[4, 0]), n(&c.bad_community_names));
        put(under(&SNMP, &[5, 0]), Value::Counter32(0));
        put(under(&SNMP, &[6, 0]), n(&c.asn_parse_errs));
        // snmpEnableAuthenTraps: disabled(2).
        put(under(&SNMP, &[30, 0]), Value::Integer(2));
        put(under(&SNMP, &[31, 0]), n(&c.silent_drops));
        put(under(&SNMP, &[32, 0]), Value::Counter32(0));
        put(
            under(&SNMP_ENGINE, &[1, 0]),
            Value::OctetString(self.engine.id().to_vec()),
        );
        put(
            under(&SNMP_ENGINE, &[2, 0]),
            Value::Integer(i64::from(self.engine.boots())),
        );
        put(
            under(&SNMP_ENGINE, &[3, 0]),
            Value::Integer(i64::from(self.engine.time())),
        );
        put(
            under(&SNMP_ENGINE, &[4, 0]),
            Value::Integer(i64::from(MAX_MESSAGE)),
        );
        for (i, counter) in [
            &c.unsupported_sec_levels,
            &c.not_in_time_windows,
            &c.unknown_user_names,
            &c.unknown_engine_ids,
            &c.wrong_digests,
            &c.decryption_errors,
        ]
        .into_iter()
        .enumerate()
        {
            put(usm_stat(i as u32 + 1), n(counter));
        }
        mib
    }

    /// The answer to one datagram, if it gets one.
    fn handle(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        bump(&self.counters.in_pkts);
        match version_of(bytes) {
            Ok(1) => self.handle_v2c(bytes),
            Ok(3) => self.handle_v3(bytes),
            Ok(_) => {
                bump(&self.counters.bad_versions);
                None
            }
            Err(_) => {
                bump(&self.counters.asn_parse_errs);
                None
            }
        }
    }

    fn handle_v2c(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let Ok(Received::V2c { community, pdu }) = decode(bytes, &|_, _| None) else {
            bump(&self.counters.asn_parse_errs);
            return None;
        };
        let keys = self.keys.read().unwrap_or_else(|e| e.into_inner());
        let taken = keys
            .community
            .as_deref()
            .is_some_and(|c| constant_time_eq(c, &community));
        if !taken {
            bump(&self.counters.bad_community_names);
            return None;
        }
        let system = keys.system.clone();
        drop(keys);
        let answer = self.answer(&pdu, &system)?;
        self.fit(&pdu, answer, MAX_MESSAGE as usize, |p| {
            encode_v2c(&community, p)
        })
    }

    fn handle_v3(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let Ok(peek) = peek_v3(bytes) else {
            bump(&self.counters.asn_parse_errs);
            return None;
        };
        let h = &peek.header;
        let reportable = h.flags & FLAG_REPORTABLE != 0;
        let request_id = peek.clear_pdu.as_ref().map(|p| p.request_id).unwrap_or(0);
        if h.flags & FLAG_PRIV != 0 && h.flags & FLAG_AUTH == 0 {
            bump(&self.counters.silent_drops);
            return None;
        }
        let report = |stat: u32, count: u32, user: Option<&LocalizedUser>| {
            if !reportable {
                return None;
            }
            let pdu = Pdu::new(
                PduKind::Report,
                request_id,
                vec![Varbind::new(&usm_stat(stat), Value::Counter32(count))],
            );
            self.encode_v3(h.msg_id, &h.context_name, user, &pdu).ok()
        };
        if h.engine_id != self.engine.id() {
            let n = bump(&self.counters.unknown_engine_ids);
            return report(UNKNOWN_ENGINE_IDS, n, None);
        }
        let keys = self.keys.read().unwrap_or_else(|e| e.into_inner());
        let Some(user) = keys.users.get(&h.user_name).cloned() else {
            drop(keys);
            let n = bump(&self.counters.unknown_user_names);
            return report(UNKNOWN_USER_NAMES, n, None);
        };
        let system = keys.system.clone();
        drop(keys);
        // Taken at the user's own level only: neither less nor more.
        let asks_auth = h.flags & FLAG_AUTH != 0;
        let asks_priv = h.flags & FLAG_PRIV != 0;
        if asks_auth != user.auth.is_some() || asks_priv != user.privacy.is_some() {
            let n = bump(&self.counters.unsupported_sec_levels);
            return report(UNSUPPORTED_SEC_LEVELS, n, None);
        }
        let received = match decode(bytes, &|_, _| Some(user.clone())) {
            Ok(r) => r,
            Err(SnmpError::Auth(_)) => {
                let n = bump(&self.counters.wrong_digests);
                return report(WRONG_DIGESTS, n, None);
            }
            Err(_) if asks_priv => {
                let n = bump(&self.counters.decryption_errors);
                return report(DECRYPTION_ERRORS, n, None);
            }
            Err(_) => {
                bump(&self.counters.asn_parse_errs);
                return None;
            }
        };
        let Received::V3 { header, pdu } = received else {
            return None;
        };
        if asks_auth
            && (header.engine_boots != self.engine.boots()
                || header.engine_time.abs_diff(self.engine.time()) > TIME_WINDOW)
        {
            let n = bump(&self.counters.not_in_time_windows);
            // Authenticated, so the manager takes our boots and time from
            // it; never encrypted (RFC 3414 §3.1.1 b).
            let signed = LocalizedUser {
                privacy: None,
                ..user.clone()
            };
            let pdu = Pdu::new(
                PduKind::Report,
                pdu.request_id,
                vec![Varbind::new(
                    &usm_stat(NOT_IN_TIME_WINDOWS),
                    Value::Counter32(n),
                )],
            );
            return reportable
                .then(|| self.encode_v3(h.msg_id, &header.context_name, Some(&signed), &pdu))?
                .ok();
        }
        let answer = self.answer(&pdu, &system)?;
        self.fit(&pdu, answer, peek.max_size as usize, |p| {
            self.encode_v3(h.msg_id, &header.context_name, Some(&user), p)
        })
    }

    fn encode_v3(
        &self,
        msg_id: i32,
        context_name: &[u8],
        user: Option<&LocalizedUser>,
        pdu: &Pdu,
    ) -> Result<Vec<u8>, SnmpError> {
        let header = V3Header {
            msg_id,
            reportable: false,
            engine_id: self.engine.id(),
            engine_boots: self.engine.boots(),
            engine_time: self.engine.time(),
            user,
            context_engine_id: self.engine.id(),
            context_name,
            salt: self.salt.fetch_add(1, Ordering::Relaxed),
        };
        encode_v3(&header, pdu)
    }

    /// Encode `answer`, cutting a GetBulk's repetitions until it fits in
    /// `max`; another answer too big is `tooBig` with no varbinds.
    fn fit(
        &self,
        request: &Pdu,
        mut answer: Pdu,
        max: usize,
        encode: impl Fn(&Pdu) -> Result<Vec<u8>, SnmpError>,
    ) -> Option<Vec<u8>> {
        loop {
            let bytes = match encode(&answer) {
                Ok(b) => b,
                Err(e) => {
                    warn!(error = %e, "SNMP agent: an answer could not be encoded");
                    return None;
                }
            };
            if bytes.len() <= max {
                return Some(bytes);
            }
            let keep = answer.varbinds.len() * 3 / 4;
            if request.kind == PduKind::GetBulk && keep >= 1 {
                answer.varbinds.truncate(keep);
                continue;
            }
            let mut too_big = Pdu::new(PduKind::Response, request.request_id, Vec::new());
            too_big.error_status = 1;
            return encode(&too_big).ok();
        }
    }

    /// The Response to a request PDU; nothing for anything else.
    fn answer(&self, pdu: &Pdu, system: &SystemInfo) -> Option<Pdu> {
        let own = self.own(system);
        let served = self.mib();
        let view = View {
            a: &own,
            b: &served,
        };
        let mut answer = Pdu::new(PduKind::Response, pdu.request_id, Vec::new());
        match pdu.kind {
            PduKind::Get => {
                answer.varbinds = pdu
                    .varbinds
                    .iter()
                    .map(|v| Varbind {
                        oid: v.oid.clone(),
                        value: view.get(&v.oid),
                    })
                    .collect();
            }
            PduKind::GetNext => {
                answer.varbinds = pdu.varbinds.iter().map(|v| view.next(&v.oid)).collect();
            }
            PduKind::GetBulk => {
                let non_repeaters = (pdu.error_status as usize).min(pdu.varbinds.len());
                let repetitions = pdu.error_index as usize;
                let (singles, repeaters) = pdu.varbinds.split_at(non_repeaters);
                answer.varbinds = singles.iter().map(|v| view.next(&v.oid)).collect();
                let mut from: Vec<Vec<u32>> = repeaters.iter().map(|v| v.oid.clone()).collect();
                'rows: for _ in 0..repetitions {
                    let mut all_done = true;
                    for oid in from.iter_mut() {
                        if answer.varbinds.len() >= MAX_BULK_VARBINDS {
                            break 'rows;
                        }
                        let next = view.next(oid);
                        if next.value != Value::EndOfMibView {
                            all_done = false;
                            *oid = next.oid.clone();
                        }
                        answer.varbinds.push(next);
                    }
                    if all_done {
                        break;
                    }
                }
            }
            PduKind::Set => {
                answer.varbinds = pdu.varbinds.clone();
                answer.error_status = NOT_WRITABLE;
                answer.error_index = 1;
            }
            _ => {
                bump(&self.counters.silent_drops);
                return None;
            }
        }
        Some(answer)
    }
}

impl Keys {
    fn of(config: &AgentConfig, engine_id: &[u8]) -> Self {
        Self {
            community: config.community.as_ref().map(|c| c.as_bytes().to_vec()),
            users: config
                .users
                .iter()
                .map(|u| (u.name.clone(), u.localized(engine_id)))
                .collect(),
            system: config.system.clone(),
        }
    }
}

/// Two MIBs read as one; `a` wins where both hold an OID.
struct View<'a> {
    a: &'a Mib,
    b: &'a Mib,
}

impl View<'_> {
    fn get(&self, oid: &[u32]) -> Value {
        if let Some(v) = self.a.get(oid).or_else(|| self.b.get(oid)) {
            return v.clone();
        }
        // An object this agent has, not this instance of it.
        let object = &oid[..oid.len().saturating_sub(1)];
        let known = |m: &Mib| {
            m.range::<[u32], _>((Bound::Included(object), Bound::Unbounded))
                .next()
                .is_some_and(|(k, _)| k.starts_with(object) && !object.is_empty())
        };
        if known(self.a) || known(self.b) {
            Value::NoSuchInstance
        } else {
            Value::NoSuchObject
        }
    }

    fn next(&self, oid: &[u32]) -> Varbind {
        let after = |m: &'_ Mib| {
            m.range::<[u32], _>((Bound::Excluded(oid), Bound::Unbounded))
                .next()
                .map(|(k, v)| (k.clone(), v.clone()))
        };
        let found = match (after(self.a), after(self.b)) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        };
        match found {
            Some((oid, value)) => Varbind { oid, value },
            None => Varbind {
                oid: oid.to_vec(),
                value: Value::EndOfMibView,
            },
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Make the agent's answer to `bytes` without a socket (tests).
#[doc(hidden)]
pub fn answer_once(
    engine: Arc<LocalEngine>,
    config: AgentConfig,
    source: MibSource,
    bytes: &[u8],
) -> Option<Vec<u8>> {
    Inner::new(engine, config, source).handle(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usm::{AuthProtocol, PrivProtocol};

    fn engine() -> Arc<LocalEngine> {
        Arc::new(LocalEngine::ephemeral(crate::engine_id_text("agent")))
    }

    fn source() -> MibSource {
        Arc::new(|| {
            let mut mib = Mib::new();
            mib.insert(
                vec![1, 3, 6, 1, 4, 1, 68132, 1, 1, 2, 1, 2, 1],
                Value::text("a"),
            );
            mib.insert(
                vec![1, 3, 6, 1, 4, 1, 68132, 1, 1, 2, 1, 2, 2],
                Value::text("b"),
            );
            mib
        })
    }

    fn config() -> AgentConfig {
        AgentConfig {
            community: Some("public-ro".into()),
            users: vec![UsmUser::new(
                "ops",
                AuthProtocol::Sha256,
                "authpass1",
                Some((PrivProtocol::Aes128, "privpass1")),
            )
            .unwrap()],
            system: SystemInfo {
                descr: "FCP test".into(),
                object_id: vec![1, 3, 6, 1, 4, 1, 68132, 1, 3, 1],
                name: "node-1".into(),
                contact: "ops@example.com".into(),
                location: "rack 4".into(),
            },
        }
    }

    fn v2c(inner: &Inner, community: &str, pdu: &Pdu) -> Option<Pdu> {
        let answer = inner.handle(&encode_v2c(community.as_bytes(), pdu).unwrap())?;
        Some(decode(&answer, &|_, _| None).unwrap().pdu().clone())
    }

    #[test]
    fn get_next_and_bulk_walk_the_agent_s_own_and_the_process_s_objects() {
        let inner = Inner::new(engine(), config(), source());
        let get = Pdu::new(
            PduKind::Get,
            1,
            vec![
                Varbind::new(&[1, 3, 6, 1, 2, 1, 1, 5, 0], Value::Null),
                Varbind::new(&[1, 3, 6, 1, 2, 1, 1, 5, 1], Value::Null),
                Varbind::new(&[1, 3, 6, 1, 9, 9], Value::Null),
            ],
        );
        let got = v2c(&inner, "public-ro", &get).unwrap();
        assert_eq!(got.varbinds[0].value, Value::text("node-1"));
        assert_eq!(got.varbinds[1].value, Value::NoSuchInstance);
        assert_eq!(got.varbinds[2].value, Value::NoSuchObject);

        // The last of system's, then into the process's, then the end.
        let next = Pdu::new(
            PduKind::GetNext,
            2,
            vec![Varbind::new(
                &[1, 3, 6, 1, 4, 1, 68132, 1, 1, 2, 1, 2, 1],
                Value::Null,
            )],
        );
        let got = v2c(&inner, "public-ro", &next).unwrap();
        assert_eq!(got.varbinds[0].value, Value::text("b"));
        let next = Pdu::new(
            PduKind::GetNext,
            3,
            vec![Varbind::new(
                &[1, 3, 6, 1, 4, 1, 68132, 1, 1, 2, 1, 2, 2],
                Value::Null,
            )],
        );
        // After the enterprise arc: snmpEngine, then usmStats, then the end.
        let got = v2c(&inner, "public-ro", &next).unwrap();
        assert_eq!(got.varbinds[0].oid, under(&SNMP_ENGINE, &[1, 0]));
        let next = Pdu::new(
            PduKind::GetNext,
            3,
            vec![Varbind::new(&usm_stat(DECRYPTION_ERRORS), Value::Null)],
        );
        let got = v2c(&inner, "public-ro", &next).unwrap();
        assert_eq!(got.varbinds[0].value, Value::EndOfMibView);

        // One non-repeater, two repeaters for three rows.
        let mut bulk = Pdu::new(
            PduKind::GetBulk,
            4,
            vec![
                Varbind::new(&[1, 3, 6, 1, 2, 1, 1], Value::Null),
                Varbind::new(&[1, 3, 6, 1, 2, 1, 1, 3], Value::Null),
                Varbind::new(&[1, 3, 6, 1, 4, 1, 68132, 1, 1, 2], Value::Null),
            ],
        );
        bulk.error_status = 1;
        bulk.error_index = 3;
        let got = v2c(&inner, "public-ro", &bulk).unwrap();
        let oids: Vec<&[u32]> = got.varbinds.iter().map(|v| v.oid.as_slice()).collect();
        assert_eq!(oids[0], &[1, 3, 6, 1, 2, 1, 1, 1, 0]);
        assert_eq!(oids[1], &[1, 3, 6, 1, 2, 1, 1, 3, 0]);
        assert_eq!(oids[2], &[1, 3, 6, 1, 4, 1, 68132, 1, 1, 2, 1, 2, 1]);
        assert_eq!(oids[3], &[1, 3, 6, 1, 2, 1, 1, 4, 0]);
        assert_eq!(oids[4], &[1, 3, 6, 1, 4, 1, 68132, 1, 1, 2, 1, 2, 2]);
        assert_eq!(oids[6], under(&SNMP_ENGINE, &[1, 0]).as_slice());
        assert_eq!(got.varbinds.len(), 7);

        // No set; a wrong community gets nothing and is counted.
        let set = Pdu::new(
            PduKind::Set,
            5,
            vec![Varbind::new(&[1, 3, 6, 1, 2, 1, 1, 5, 0], Value::text("x"))],
        );
        assert_eq!(
            v2c(&inner, "public-ro", &set).unwrap().error_status,
            NOT_WRITABLE
        );
        assert!(v2c(&inner, "public", &get).is_none());
        let got = v2c(
            &inner,
            "public-ro",
            &Pdu::new(
                PduKind::Get,
                6,
                vec![Varbind::new(&[1, 3, 6, 1, 2, 1, 11, 4, 0], Value::Null)],
            ),
        )
        .unwrap();
        assert_eq!(got.varbinds[0].value, Value::Counter32(1));
    }

    #[test]
    fn a_v3_request_is_discovered_synchronized_and_answered() {
        let engine = engine();
        let inner = Inner::new(Arc::clone(&engine), config(), source());
        let ops = config().users[0].clone();
        let get = Pdu::new(
            PduKind::Get,
            9,
            vec![Varbind::new(&[1, 3, 6, 1, 2, 1, 1, 5, 0], Value::Null)],
        );
        let send = |engine_id: &[u8], boots, time, user: Option<&LocalizedUser>| {
            let header = V3Header {
                msg_id: 77,
                reportable: true,
                engine_id,
                engine_boots: boots,
                engine_time: time,
                user,
                context_engine_id: engine_id,
                context_name: b"",
                salt: 1,
            };
            inner.handle(&encode_v3(&header, &get).unwrap())
        };
        // Discovery: no engine id, no user; the Report names the engine.
        let report = send(b"", 0, 0, None).unwrap();
        let peek = peek_v3(&report).unwrap();
        assert_eq!(peek.header.engine_id, engine.id());
        assert_eq!(peek.header.msg_id, 77);
        let pdu = peek.clear_pdu.unwrap();
        assert_eq!(pdu.kind, PduKind::Report);
        assert_eq!(pdu.varbinds[0].oid, usm_stat(UNKNOWN_ENGINE_IDS));

        // Out of the window: an authenticated Report with our time.
        let keyed = ops.localized(engine.id());
        let report = send(
            engine.id(),
            engine.boots(),
            engine.time() + 1000,
            Some(&keyed),
        )
        .unwrap();
        let back = decode(&report, &|e, _| Some(ops.localized(e))).unwrap();
        assert_eq!(back.pdu().varbinds[0].oid, usm_stat(NOT_IN_TIME_WINDOWS));

        // In the window: answered, encrypted.
        let answer = send(engine.id(), engine.boots(), engine.time(), Some(&keyed)).unwrap();
        let back = decode(&answer, &|e, _| Some(ops.localized(e))).unwrap();
        assert_eq!(back.pdu().kind, PduKind::Response);
        assert_eq!(back.pdu().varbinds[0].value, Value::text("node-1"));

        // A wrong key, an unknown user, a lower level.
        let wrong = UsmUser::new(
            "ops",
            AuthProtocol::Sha256,
            "authpass2",
            Some((PrivProtocol::Aes128, "privpass1")),
        )
        .unwrap()
        .localized(engine.id());
        let report = send(engine.id(), engine.boots(), engine.time(), Some(&wrong)).unwrap();
        assert_eq!(
            peek_v3(&report).unwrap().clear_pdu.unwrap().varbinds[0].oid,
            usm_stat(WRONG_DIGESTS)
        );
        let stranger = UsmUser::new("eve", AuthProtocol::Sha256, "authpass1", None)
            .unwrap()
            .localized(engine.id());
        let report = send(engine.id(), engine.boots(), engine.time(), Some(&stranger)).unwrap();
        assert_eq!(
            peek_v3(&report).unwrap().clear_pdu.unwrap().varbinds[0].oid,
            usm_stat(UNKNOWN_USER_NAMES)
        );
        let lower = LocalizedUser {
            privacy: None,
            ..keyed.clone()
        };
        let report = send(engine.id(), engine.boots(), engine.time(), Some(&lower)).unwrap();
        assert_eq!(
            peek_v3(&report).unwrap().clear_pdu.unwrap().varbinds[0].oid,
            usm_stat(UNSUPPORTED_SEC_LEVELS)
        );
    }

    #[test]
    fn a_bulk_too_big_for_the_manager_is_cut_to_fit() {
        let big: MibSource = Arc::new(|| {
            (0..500u32)
                .map(|i| {
                    (
                        vec![1, 3, 6, 1, 4, 1, 68132, 9, i],
                        Value::text("x".repeat(100)),
                    )
                })
                .collect()
        });
        let inner = Inner::new(engine(), config(), big);
        let mut bulk = Pdu::new(
            PduKind::GetBulk,
            1,
            vec![Varbind::new(&[1, 3, 6, 1, 4, 1, 68132, 9], Value::Null)],
        );
        bulk.error_index = 500;
        let got = v2c(&inner, "public-ro", &bulk).unwrap();
        assert!(!got.varbinds.is_empty());
        let bytes = encode_v2c(b"public-ro", &got).unwrap();
        assert!(bytes.len() <= MAX_MESSAGE as usize);
    }
}
