//! A stand-in SIPREC recording server (SRS, RFC 7866) for tests
//! (`docs/SIPREC.md` §5).
//!
//! [`StandInSrs`] listens on a UDP port, or with [`StandInSrs::start_tls`]
//! for TLS, and answers a recording client's INVITE when it is one: `Require: siprec`, `+sip.src` on the Contact, and a
//! `multipart/mixed` body with an SDP offer and RFC 7865 metadata that
//! parses. Each offered audio section is received on a [`MediaLeg`] of its
//! own, answered `recvonly` with the section's label, so a test asks what
//! the stream labelled `1` heard. An `RTP/SAVP` section with an `a=crypto`
//! key is received on a relay that decrypts each packet with that key
//! before the stream hears it, so a stream that heard its tone over SRTP
//! proves the key. A re-INVITE in a session (hold, resume, a transfer's
//! metadata) is kept as one of its [`SrsSession::reoffers`] and answered
//! from the same ports. Anything else is refused, and every request is
//! kept for the test to look at.
//!
//! It answers by hand, without a transaction layer: a retransmitted INVITE
//! gets the same answer, ACK is taken, BYE and OPTIONS get 200.

use crate::media::MediaLeg;
use anyhow::{anyhow, Result};
use bytes::Bytes;
use forge_siprec::rfc7865::{self, Metadata};
use sip_core::{MultipartBody, Request};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// What the server is to do with the next recording INVITE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SrsBehaviour {
    /// Answer it.
    Answer,
    /// Refuse it with this status.
    Refuse(u16),
    /// Say nothing, to INVITE or OPTIONS: a server that is down.
    Ignore,
}

/// A request the server received.
#[derive(Debug, Clone)]
pub struct Received {
    pub method: String,
    pub call_id: String,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
    /// What the server answered, when it answered.
    pub status: Option<u16>,
}

impl Received {
    /// The first header named `name`, case ignored.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A recording session the server took.
pub struct SrsSession {
    pub call_id: String,
    /// The offer's SDP, as received.
    pub offer: String,
    /// The metadata, as parsed.
    pub metadata: Metadata,
    /// The raw metadata document.
    pub metadata_xml: String,
    /// Each stream by its `a=label`.
    pub streams: HashMap<String, MediaLeg>,
    /// When it ended: the client's BYE, or the server's own.
    pub ended: Option<Instant>,
    /// Each re-INVITE in the session, in order.
    pub reoffers: Vec<Reoffer>,
    /// The SRTP streams' relays by label.
    srtp: HashMap<String, SrtpRelay>,
    /// The dialog, for the server's own BYE.
    dialog: SrsDialog,
}

/// A re-INVITE in a session.
#[derive(Debug, Clone)]
pub struct Reoffer {
    /// The offer's SDP.
    pub sdp: String,
    /// Its metadata, when it carried a partial update.
    pub metadata: Option<Metadata>,
}

impl Reoffer {
    /// The direction of the section labelled `label`: `sendonly`,
    /// `inactive`, ...
    pub fn direction(&self, label: &str) -> Option<String> {
        sections(&self.sdp)
            .into_iter()
            .find(|s| s.label.as_deref() == Some(label))
            .map(|s| s.direction)
    }
}

/// An SRTP stream's relay: what it decrypted and what it could not.
struct SrtpRelay {
    decrypted: Arc<AtomicU64>,
    failed: Arc<AtomicU64>,
    port: u16,
    task: JoinHandle<()>,
}

impl Drop for SrtpRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// How the server reaches a client: back over UDP, or down its TLS
/// connection.
#[derive(Clone)]
enum Link {
    Udp(Arc<UdpSocket>, SocketAddr),
    Stream(mpsc::UnboundedSender<Vec<u8>>),
}

impl Link {
    async fn send(&self, bytes: &[u8]) -> Result<()> {
        match self {
            Link::Udp(socket, to) => {
                socket.send_to(bytes, to).await?;
            }
            Link::Stream(tx) => tx
                .send(bytes.to_vec())
                .map_err(|_| anyhow!("the connection is closed"))?,
        }
        Ok(())
    }
}

/// What the server needs to send a request in a session's dialog.
#[derive(Clone)]
struct SrsDialog {
    /// How the client's INVITE came.
    link: Link,
    /// The client's Contact URI.
    target: String,
    /// The server's side (the INVITE's To, with the server's tag).
    local: String,
    /// The client's side (the INVITE's From).
    remote: String,
}

impl SrsSession {
    /// The stream labelled `label`.
    pub fn stream(&self, label: &str) -> &MediaLeg {
        self.streams
            .get(label)
            .unwrap_or_else(|| panic!("no stream labelled {label}"))
    }

    /// Whether the stream labelled `label` was offered SRTP.
    pub fn is_srtp(&self, label: &str) -> bool {
        self.srtp.contains_key(label)
    }

    /// The SRTP packets of stream `label` that decrypted with the offer's
    /// key, and those that did not.
    pub fn srtp_packets(&self, label: &str) -> (u64, u64) {
        self.srtp
            .get(label)
            .map(|r| {
                (
                    r.decrypted.load(Ordering::Relaxed),
                    r.failed.load(Ordering::Relaxed),
                )
            })
            .unwrap_or_default()
    }
}

struct State {
    behaviour: SrsBehaviour,
    received: Vec<Received>,
    sessions: Vec<Arc<tokio::sync::Mutex<SrsSession>>>,
    /// The same sessions by Call-ID.
    by_call_id: HashMap<String, Arc<tokio::sync::Mutex<SrsSession>>>,
    /// The answer to each INVITE by Call-ID and CSeq, for its
    /// retransmissions.
    answers: HashMap<String, Vec<u8>>,
    /// The responses to the server's own requests: method and status.
    responses: Vec<(String, u16)>,
    /// The account a new INVITE must prove with a digest
    /// ([`StandInSrs::require_digest`]): realm, username and password.
    account: Option<(String, String, String)>,
    /// The usernames whose digest a new INVITE proved, in order.
    proved: Vec<String>,
}

/// A stand-in SIPREC recording server on a UDP port, or a TLS one.
pub struct StandInSrs {
    addr: SocketAddr,
    tls: bool,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Drop for StandInSrs {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl StandInSrs {
    fn new_state() -> Arc<Mutex<State>> {
        Arc::new(Mutex::new(State {
            behaviour: SrsBehaviour::Answer,
            received: Vec::new(),
            sessions: Vec::new(),
            by_call_id: HashMap::new(),
            answers: HashMap::new(),
            responses: Vec::new(),
            account: None,
            proved: Vec::new(),
        }))
    }

    /// Challenge every new recording INVITE with a digest (401) until it
    /// proves `username` and `password` in `realm`; a wrong proof is 403.
    pub fn require_digest(&self, realm: &str, username: &str, password: &str) {
        self.state.lock().unwrap().account = Some((realm.into(), username.into(), password.into()));
    }

    /// The usernames new INVITEs proved, in order.
    pub fn proved(&self) -> Vec<String> {
        self.state.lock().unwrap().proved.clone()
    }

    /// Listen on a free loopback UDP port.
    pub async fn start() -> Result<Self> {
        let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?);
        let addr = socket.local_addr()?;
        let state = Self::new_state();
        let task = tokio::spawn(serve(socket, Arc::clone(&state)));
        Ok(Self {
            addr,
            tls: false,
            state,
            task,
        })
    }

    /// Listen for TLS on a free loopback port, with the certificate and
    /// key in these PEM files (one for 127.0.0.1, as
    /// [`crate::certs::ClusterCa::node`] makes).
    pub async fn start_tls(cert: &Path, key: &Path) -> Result<Self> {
        crate::tls::ensure_crypto_provider();
        let certs = crate::tls::read_certs(cert)?;
        let key =
            rustls_pemfile::private_key(&mut std::io::BufReader::new(std::fs::File::open(key)?))?
                .ok_or_else(|| anyhow!("{}: no key", key.display()))?;
        let config = tokio_rustls::rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)?;
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let state = Self::new_state();
        let task = tokio::spawn(serve_tls(listener, acceptor, Arc::clone(&state)));
        Ok(Self {
            addr,
            tls: true,
            state,
            task,
        })
    }

    /// Where it listens.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Its SIP URI, as a server row names it.
    pub fn uri(&self) -> String {
        if self.tls {
            format!("sip:srs@{};transport=tls", self.addr)
        } else {
            format!("sip:srs@{}", self.addr)
        }
    }

    /// What to do with the next INVITEs.
    pub fn set_behaviour(&self, behaviour: SrsBehaviour) {
        self.state.lock().unwrap().behaviour = behaviour;
    }

    /// Every request received so far.
    pub fn received(&self) -> Vec<Received> {
        self.state.lock().unwrap().received.clone()
    }

    /// The requests of `method` received so far.
    pub fn received_of(&self, method: &str) -> Vec<Received> {
        self.received()
            .into_iter()
            .filter(|r| r.method.eq_ignore_ascii_case(method))
            .collect()
    }

    /// The `n`th session the server took, waiting up to `within` for it.
    pub async fn session(
        &self,
        n: usize,
        within: Duration,
    ) -> Option<Arc<tokio::sync::Mutex<SrsSession>>> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(s) = self.state.lock().unwrap().sessions.get(n) {
                return Some(Arc::clone(s));
            }
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// End session `n` from the server's side: a BYE to the client, as a
    /// recorder that stops or restarts does. `Ok` once it is sent; the
    /// client's answer is in [`StandInSrs::responses`].
    pub async fn hang_up(&self, n: usize) -> Result<()> {
        let session = self
            .session(n, Duration::ZERO)
            .await
            .ok_or_else(|| anyhow!("no session {n}"))?;
        let mut session = session.lock().await;
        let dialog = session.dialog.clone();
        let local = self.addr;
        let transport = if self.tls { "TLS" } else { "UDP" };
        let branch = format!("z9hG4bKsrs{}", rand::random::<u32>());
        let bye = format!(
            "BYE {target} SIP/2.0\r\nVia: SIP/2.0/{transport} {local};branch={branch}\r\n\
             Max-Forwards: 70\r\nFrom: {from}\r\nTo: {to}\r\nCall-ID: {call_id}\r\n\
             CSeq: 1 BYE\r\nContent-Length: 0\r\n\r\n",
            target = dialog.target,
            from = dialog.local,
            to = dialog.remote,
            call_id = session.call_id,
        );
        dialog.link.send(bye.as_bytes()).await?;
        session.ended = Some(Instant::now());
        Ok(())
    }

    /// The responses to the server's own requests so far: method and
    /// status.
    pub fn responses(&self) -> Vec<(String, u16)> {
        self.state.lock().unwrap().responses.clone()
    }

    /// Session `session`'s `n`th re-INVITE, waiting up to `within` for it.
    pub async fn reoffer(&self, session: usize, n: usize, within: Duration) -> Option<Reoffer> {
        let deadline = Instant::now() + within;
        let session = self.session(session, within).await?;
        loop {
            if let Some(r) = session.lock().await.reoffers.get(n) {
                return Some(r.clone());
            }
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The number of sessions the server has taken.
    pub fn sessions(&self) -> usize {
        self.state.lock().unwrap().sessions.len()
    }

    /// Wait up to `within` for session `n` to end with a BYE.
    pub async fn ended(&self, n: usize, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        let Some(session) = self.session(n, within).await else {
            return false;
        };
        loop {
            if session.lock().await.ended.is_some() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

async fn serve(socket: Arc<UdpSocket>, state: Arc<Mutex<State>>) {
    let mut buf = vec![0u8; 65_536];
    let local = socket.local_addr().ok();
    loop {
        let Ok((len, from)) = socket.recv_from(&mut buf).await else {
            return;
        };
        let datagram = Bytes::copy_from_slice(&buf[..len]);
        let link = Link::Udp(Arc::clone(&socket), from);
        message(&state, datagram, local.unwrap_or(from), link).await;
    }
}

async fn serve_tls(
    listener: TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    state: Arc<Mutex<State>>,
) {
    let local = listener.local_addr().ok();
    loop {
        let Ok((tcp, from)) = listener.accept().await else {
            return;
        };
        let (acceptor, state) = (acceptor.clone(), Arc::clone(&state));
        let local = local.unwrap_or(from);
        tokio::spawn(async move {
            let stream = match acceptor.accept(tcp).await {
                Ok(stream) => stream,
                Err(e) => {
                    tracing::warn!(error = %e, "The stand-in SRS refused a TLS connection");
                    return;
                }
            };
            let (mut reader, mut writer) = tokio::io::split(stream);
            let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
            let writing = tokio::spawn(async move {
                while let Some(bytes) = rx.recv().await {
                    if writer.write_all(&bytes).await.is_err() {
                        return;
                    }
                }
            });
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = vec![0u8; 16_384];
            loop {
                while let Some(len) = framed(&buf) {
                    let message_bytes = Bytes::copy_from_slice(&buf[..len]);
                    buf.drain(..len);
                    message(&state, message_bytes, local, Link::Stream(tx.clone())).await;
                }
                match reader.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            writing.abort();
        });
    }
}

/// The length of the first whole message in `buf` (keepalive CRLFs taken
/// as messages of their own, and ignored), once it has arrived.
fn framed(buf: &[u8]) -> Option<usize> {
    let lead = buf
        .iter()
        .take_while(|b| **b == b'\r' || **b == b'\n')
        .count();
    if lead > 0 {
        return Some(lead);
    }
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let head = String::from_utf8_lossy(&buf[..end]);
    let length: usize = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(n, _)| {
            let n = n.trim();
            n.eq_ignore_ascii_case("Content-Length") || n.eq_ignore_ascii_case("l")
        })
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0);
    (buf.len() >= end + length).then_some(end + length)
}

/// Take one message from a client.
async fn message(state: &Arc<Mutex<State>>, bytes: Bytes, local: SocketAddr, link: Link) {
    if bytes.iter().all(|b| *b == b'\r' || *b == b'\n') {
        return;
    }
    let Some(request) = sip_parse::parse_request(&bytes) else {
        if let Some(response) = sip_parse::parse_response(&bytes) {
            let method = response
                .headers()
                .get("CSeq")
                .and_then(|c| c.split_whitespace().nth(1))
                .unwrap_or("")
                .to_string();
            state
                .lock()
                .unwrap()
                .responses
                .push((method, response.code()));
        }
        return;
    };
    if let Some(answer) = handle(state, &request, local, &link).await {
        let _ = link.send(&answer).await;
    }
}

/// The answer to `request`, if it gets one.
async fn handle(
    state: &Arc<Mutex<State>>,
    request: &Request,
    local: SocketAddr,
    link: &Link,
) -> Option<Vec<u8>> {
    let method = request.method().as_str().to_string();
    let headers: Vec<(String, String)> = request
        .headers()
        .iter()
        .map(|h| (h.name().to_string(), h.value().to_string()))
        .collect();
    let call_id = request.headers().get("Call-ID").unwrap_or("").to_string();
    let tls = matches!(link, Link::Stream(_));
    let transaction = format!("{call_id} {}", request.headers().get("CSeq").unwrap_or(""));
    let mut received = Received {
        method: method.clone(),
        call_id: call_id.clone(),
        headers,
        body: request.body().clone(),
        status: None,
    };
    let (status, answer) = match method.as_str() {
        "INVITE" => {
            let retransmitted = state.lock().unwrap().answers.get(&transaction).cloned();
            let session = state.lock().unwrap().by_call_id.get(&call_id).cloned();
            match (retransmitted, session) {
                (Some(answer), _) => {
                    received.status = Some(status_of(&answer));
                    (None, Some(answer))
                }
                (None, Some(session)) => match reoffer(&mut *session.lock().await, request) {
                    Ok(sdp) => (
                        Some(200),
                        Some(respond(request, tls, 200, Some(&sdp), local, "")),
                    ),
                    Err(e) => {
                        tracing::warn!(error = %e, "The stand-in SRS refused a re-INVITE");
                        (Some(488), Some(respond(request, tls, 488, None, local, "")))
                    }
                },
                (None, None) => {
                    let (behaviour, account) = {
                        let state = state.lock().unwrap();
                        (state.behaviour, state.account.clone())
                    };
                    let tag = format!("srs{}", rand::random::<u32>());
                    let proof = account.map(|a| proves(request, a));
                    let behaviour = match proof {
                        Some(Proof::Wrong) => SrsBehaviour::Refuse(403),
                        _ => behaviour,
                    };
                    match (proof, behaviour) {
                        (Some(Proof::Missing(realm)), _) => {
                            let mut answer = respond(request, tls, 401, None, local, &tag);
                            let at = answer
                                .windows(2)
                                .position(|w| w == b"\r\n")
                                .map_or(0, |i| i + 2);
                            let header = format!(
                                "WWW-Authenticate: Digest realm=\"{realm}\", nonce=\"{}\", algorithm=MD5\r\n",
                                uuid::Uuid::new_v4().simple()
                            );
                            answer.splice(at..at, header.into_bytes());
                            (Some(401), Some(answer))
                        }
                        (Some(Proof::Proved(username)), _) => {
                            state.lock().unwrap().proved.push(username);
                            answer_by(behaviour, request, link, tls, local, &tag, state, &call_id)
                                .await
                        }
                        _ => {
                            answer_by(behaviour, request, link, tls, local, &tag, state, &call_id)
                                .await
                        }
                    }
                }
            }
        }
        "ACK" => (None, None),
        "BYE" => {
            let session = state.lock().unwrap().by_call_id.get(&call_id).cloned();
            if let Some(session) = session {
                let mut session = session.lock().await;
                if session.ended.is_none() {
                    session.ended = Some(Instant::now());
                }
            }
            (Some(200), Some(respond(request, tls, 200, None, local, "")))
        }
        _ if state.lock().unwrap().behaviour == SrsBehaviour::Ignore => (None, None),
        _ => (Some(200), Some(respond(request, tls, 200, None, local, ""))),
    };
    if let Some(status) = status {
        received.status = Some(status);
    }
    let mut state = state.lock().unwrap();
    if method == "INVITE" && status.is_some() {
        if let Some(answer) = &answer {
            state.answers.insert(transaction, answer.clone());
        }
    }
    state.received.push(received);
    answer
}

/// The answer to a new recording INVITE by `behaviour`.
#[allow(clippy::too_many_arguments)]
async fn answer_by(
    behaviour: SrsBehaviour,
    request: &Request,
    link: &Link,
    tls: bool,
    local: SocketAddr,
    tag: &str,
    state: &Arc<Mutex<State>>,
    call_id: &str,
) -> (Option<u16>, Option<Vec<u8>>) {
    match behaviour {
        SrsBehaviour::Ignore => (None, None),
        SrsBehaviour::Refuse(code) => (
            Some(code),
            Some(respond(request, tls, code, None, local, tag)),
        ),
        SrsBehaviour::Answer => match take(request, link, tag).await {
            Ok((session, sdp)) => {
                let session = Arc::new(tokio::sync::Mutex::new(session));
                let mut state = state.lock().unwrap();
                state
                    .by_call_id
                    .insert(call_id.to_string(), Arc::clone(&session));
                state.sessions.push(session);
                drop(state);
                (
                    Some(200),
                    Some(respond(request, tls, 200, Some(&sdp), local, tag)),
                )
            }
            Err(e) => {
                tracing::warn!(error = %e, "The stand-in SRS refused an INVITE");
                (
                    Some(488),
                    Some(respond(request, tls, 488, None, local, tag)),
                )
            }
        },
    }
}

/// What a new INVITE's `Authorization` proves of the account.
enum Proof {
    /// None given: challenge it in this realm.
    Missing(String),
    /// This account's.
    Proved(String),
    /// Another's, or a wrong password.
    Wrong,
}

fn proves(request: &Request, (realm, username, password): (String, String, String)) -> Proof {
    let Some(auth) = request
        .headers()
        .get("Authorization")
        .map(|v| v.to_string())
    else {
        return Proof::Missing(realm);
    };
    let p = |name: &str| crate::phone::digest_param(&auth, name).unwrap_or_default();
    let hex = |text: String| format!("{:x}", md5::compute(text));
    let ha1 = hex(format!("{username}:{realm}:{password}"));
    let ha2 = hex(format!("INVITE:{}", p("uri")));
    let expected = match p("qop").as_str() {
        "" => hex(format!("{ha1}:{}:{ha2}", p("nonce"))),
        qop => hex(format!(
            "{ha1}:{}:{}:{}:{qop}:{ha2}",
            p("nonce"),
            p("nc"),
            p("cnonce")
        )),
    };
    if p("username") == username && p("response") == expected {
        Proof::Proved(username)
    } else {
        Proof::Wrong
    }
}

fn status_of(answer: &[u8]) -> u16 {
    String::from_utf8_lossy(answer)
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0)
}

/// A recording session from a recording client's INVITE, and the SDP that
/// answers it; why not, when it is no such INVITE.
async fn take(request: &Request, link: &Link, tag: &str) -> Result<(SrsSession, String)> {
    let headers = request.headers();
    let requires = headers
        .get_all("Require")
        .flat_map(|v| v.split(','))
        .any(|t| t.trim().eq_ignore_ascii_case("siprec"));
    if !requires {
        return Err(anyhow!("no Require: siprec"));
    }
    let contact = headers.get("Contact").unwrap_or("");
    if !is_src(contact) {
        return Err(anyhow!("no +sip.src on the Contact {contact:?}"));
    }
    let content_type = headers
        .get("Content-Type")
        .ok_or_else(|| anyhow!("no Content-Type"))?;
    let body = MultipartBody::parse(content_type, request.body())
        .map_err(|e| anyhow!("not a multipart body: {e}"))?;
    let offer = body
        .part_by_type("application/sdp")
        .ok_or_else(|| anyhow!("no SDP part"))?;
    let offer = String::from_utf8_lossy(offer.body()).into_owned();
    let (metadata, metadata_xml) =
        metadata_of(&body)?.ok_or_else(|| anyhow!("no {} part", rfc7865::CONTENT_TYPE))?;

    let mut streams = HashMap::new();
    let mut srtp = HashMap::new();
    let mut ports = HashMap::new();
    for section in sections(&offer) {
        let label = section
            .label
            .clone()
            .ok_or_else(|| anyhow!("a section without a label"))?;
        if section.direction != "sendonly" {
            return Err(anyhow!("section {label} is not sendonly"));
        }
        let leg = MediaLeg::open().await?;
        let port = match &section.crypto {
            Some((suite, key)) => {
                let relay = relay(suite, key, leg.local_port).await?;
                let port = relay.port;
                srtp.insert(label.clone(), relay);
                port
            }
            None => leg.local_port,
        };
        ports.insert(label.clone(), port);
        if streams.insert(label.clone(), leg).is_some() {
            return Err(anyhow!("two sections labelled {label}"));
        }
    }
    if streams.is_empty() {
        return Err(anyhow!("no audio sections"));
    }
    let answer = answer_sdp(&offer, &ports)?;
    let call_id = headers.get("Call-ID").unwrap_or("").to_string();
    let target = match (contact.find('<'), contact.find('>')) {
        (Some(open), Some(close)) if open < close => contact[open + 1..close].to_string(),
        _ => return Err(anyhow!("a Contact without a URI: {contact:?}")),
    };
    let dialog = SrsDialog {
        link: link.clone(),
        target,
        local: format!("{};tag={tag}", headers.get("To").unwrap_or("")),
        remote: headers.get("From").unwrap_or("").to_string(),
    };
    Ok((
        SrsSession {
            call_id,
            offer,
            metadata,
            metadata_xml,
            streams,
            ended: None,
            reoffers: Vec::new(),
            srtp,
            dialog,
        },
        answer,
    ))
}

/// A re-INVITE in `session`: kept, and answered from the session's ports.
fn reoffer(session: &mut SrsSession, request: &Request) -> Result<String> {
    if session.ended.is_some() {
        return Err(anyhow!("the session has ended"));
    }
    let headers = request.headers();
    let contact = headers.get("Contact").unwrap_or("");
    if !is_src(contact) {
        return Err(anyhow!(
            "no +sip.src on the re-INVITE's Contact {contact:?}"
        ));
    }
    let content_type = headers.get("Content-Type").unwrap_or("");
    let (sdp, metadata) = if content_type
        .trim()
        .to_ascii_lowercase()
        .starts_with("multipart/")
    {
        let body = MultipartBody::parse(content_type, request.body())
            .map_err(|e| anyhow!("not a multipart body: {e}"))?;
        let sdp = body
            .part_by_type("application/sdp")
            .ok_or_else(|| anyhow!("no SDP part"))?;
        (
            String::from_utf8_lossy(sdp.body()).into_owned(),
            metadata_of(&body)?.map(|(m, _)| m),
        )
    } else {
        (String::from_utf8_lossy(request.body()).into_owned(), None)
    };
    let mut ports = HashMap::new();
    for section in sections(&sdp) {
        let label = section
            .label
            .ok_or_else(|| anyhow!("a section without a label"))?;
        let port = match (session.srtp.get(&label), session.streams.get(&label)) {
            (Some(relay), _) => relay.port,
            (None, Some(leg)) => leg.local_port,
            (None, None) => return Err(anyhow!("a new stream {label}")),
        };
        ports.insert(label, port);
    }
    let answer = answer_sdp(&sdp, &ports)?;
    session.reoffers.push(Reoffer { sdp, metadata });
    Ok(answer)
}

/// Whether a Contact carries `+sip.src`.
fn is_src(contact: &str) -> bool {
    let params = contact.rsplit_once('>').map(|(_, p)| p).unwrap_or("");
    params.split(';').any(|p| p.trim() == "+sip.src")
}

/// The metadata part of a body, parsed, when it has one.
fn metadata_of(body: &MultipartBody) -> Result<Option<(Metadata, String)>> {
    let Some(part) = body.part_by_type(rfc7865::CONTENT_TYPE) else {
        return Ok(None);
    };
    let disposition = part.header("Content-Disposition").unwrap_or("");
    if !disposition.trim().starts_with("recording-session") {
        return Err(anyhow!("the metadata's disposition is {disposition:?}"));
    }
    let xml = String::from_utf8_lossy(part.body()).into_owned();
    let metadata = Metadata::parse(&xml).map_err(|e| anyhow!("the metadata: {e}"))?;
    Ok(Some((metadata, xml)))
}

/// An offered audio section, as the stand-in reads it.
struct Section {
    proto: String,
    formats: String,
    label: Option<String>,
    direction: String,
    /// The suite and the `inline:` key.
    crypto: Option<(String, String)>,
}

fn sections(sdp: &str) -> Vec<Section> {
    let mut out = Vec::new();
    for section in sdp.split("\nm=").skip(1) {
        let mut lines = section.lines();
        let fields: Vec<&str> = lines.next().unwrap_or("").split_whitespace().collect();
        if fields.first() != Some(&"audio") || fields.len() < 4 {
            continue;
        }
        let mut s = Section {
            proto: fields[2].to_string(),
            formats: fields[3..].join(" "),
            label: None,
            direction: "sendrecv".into(),
            crypto: None,
        };
        for line in lines.map(str::trim) {
            if let Some(l) = line.strip_prefix("a=label:") {
                s.label = Some(l.trim().to_string());
            } else if let Some(c) = line.strip_prefix("a=crypto:") {
                let mut parts = c.split_whitespace().skip(1);
                if let (Some(suite), Some(key)) = (parts.next(), parts.next()) {
                    s.crypto = Some((suite.to_string(), key.to_string()));
                }
            } else if let Some(d) = line.strip_prefix("a=") {
                if matches!(d, "sendonly" | "recvonly" | "sendrecv" | "inactive") {
                    s.direction = d.to_string();
                }
            }
        }
        out.push(s);
    }
    out
}

/// The answer to `offer`: each section received at its port, `recvonly`
/// (or `inactive` to an `inactive` one), SRTP answered with a key of the
/// stand-in's own.
fn answer_sdp(offer: &str, ports: &HashMap<String, u16>) -> Result<String> {
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut answer =
        format!("v=0\r\no=SRS 1 1 IN IP4 {loopback}\r\ns=-\r\nc=IN IP4 {loopback}\r\nt=0 0\r\n");
    for section in sections(offer) {
        let label = section
            .label
            .ok_or_else(|| anyhow!("a section without a label"))?;
        let port = ports
            .get(&label)
            .ok_or_else(|| anyhow!("no port for stream {label}"))?;
        let direction = if section.direction == "inactive" {
            "inactive"
        } else {
            "recvonly"
        };
        answer.push_str(&format!(
            "m=audio {port} {} {}\r\na=label:{label}\r\na={direction}\r\n",
            section.proto, section.formats
        ));
        if let Some((suite, _)) = section.crypto {
            let (_, inline) =
                fcp_media::sdp::generate_srtp_key_material().map_err(|e| anyhow!("a key: {e}"))?;
            answer.push_str(&format!("a=crypto:1 {suite} inline:{inline}\r\n"));
        }
    }
    Ok(answer)
}

/// A relay for an SRTP stream: each packet decrypted with the offer's key
/// and sent on, plain, to the stream's leg at `leg_port`.
async fn relay(suite: &str, key: &str, leg_port: u16) -> Result<SrtpRelay> {
    let (master_key, master_salt, profile) = fcp_media::sdp::decode_sdes_key_params(key, suite)
        .map_err(|e| anyhow!("the offer's key: {e}"))?;
    let material = forge_rtp::srtp::SrtpKeyMaterial::new(master_key, master_salt, profile)
        .map_err(|e| anyhow!("the offer's key: {e}"))?;
    let mut context = forge_rtp::srtp::SrtpContext::new();
    context.set_remote_key(material);
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = socket.local_addr()?.port();
    let (decrypted, failed) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let (ok, bad) = (Arc::clone(&decrypted), Arc::clone(&failed));
    let leg = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), leg_port);
    let task = tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        loop {
            let Ok((len, _)) = socket.recv_from(&mut buf).await else {
                return;
            };
            match context.unprotect_rtp(&buf[..len]) {
                Ok(plain) => {
                    ok.fetch_add(1, Ordering::Relaxed);
                    let _ = socket.send_to(&plain, leg).await;
                }
                Err(_) => {
                    bad.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    });
    Ok(SrtpRelay {
        decrypted,
        failed,
        port,
        task,
    })
}

/// A response to `request`.
fn respond(
    request: &Request,
    tls: bool,
    code: u16,
    sdp: Option<&str>,
    local: SocketAddr,
    tag: &str,
) -> Vec<u8> {
    let reason = match code {
        200 => "OK",
        488 => "Not Acceptable Here",
        _ => "Refused",
    };
    let headers = request.headers();
    let mut out = format!("SIP/2.0 {code} {reason}\r\n");
    for via in headers.get_all("Via") {
        out.push_str(&format!("Via: {via}\r\n"));
    }
    for name in ["From", "Call-ID", "CSeq"] {
        if let Some(value) = headers.get(name) {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    let to = headers.get("To").unwrap_or("");
    if to.contains(";tag=") || request.method().as_str() != "INVITE" {
        out.push_str(&format!("To: {to}\r\n"));
    } else {
        out.push_str(&format!("To: {to};tag={tag}\r\n"));
    }
    if request.method().as_str() == "INVITE" && code == 200 {
        let transport = if tls { ";transport=tls" } else { "" };
        out.push_str(&format!("Contact: <sip:srs@{local}{transport}>\r\n"));
    }
    match sdp {
        Some(sdp) => out.push_str(&format!(
            "Content-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{sdp}",
            sdp.len()
        )),
        None => out.push_str("Content-Length: 0\r\n\r\n"),
    }
    out.into_bytes()
}
