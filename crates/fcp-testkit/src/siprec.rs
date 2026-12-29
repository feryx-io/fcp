//! A stand-in SIPREC recording server (SRS, RFC 7866) for tests
//! (`docs/SIPREC.md` §5).
//!
//! [`StandInSrs`] listens on a UDP port and answers a recording client's
//! INVITE when it is one: `Require: siprec`, `+sip.src` on the Contact, and a
//! `multipart/mixed` body with an SDP offer and RFC 7865 metadata that
//! parses. Each offered audio section is received on a [`MediaLeg`] of its
//! own, answered `recvonly` with the section's label, so a test asks what
//! the stream labelled `1` heard. Anything else is refused, and every
//! request is kept for the test to look at.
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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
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
    /// The dialog, for the server's own BYE.
    dialog: SrsDialog,
}

/// What the server needs to send a request in a session's dialog.
#[derive(Clone)]
struct SrsDialog {
    /// Where the client's INVITE came from.
    peer: SocketAddr,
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
}

struct State {
    behaviour: SrsBehaviour,
    received: Vec<Received>,
    sessions: Vec<Arc<tokio::sync::Mutex<SrsSession>>>,
    /// The answer to each INVITE by Call-ID, for its retransmissions.
    answers: HashMap<String, Vec<u8>>,
    /// The responses to the server's own requests: method and status.
    responses: Vec<(String, u16)>,
}

/// A stand-in SIPREC recording server on a UDP port.
pub struct StandInSrs {
    addr: SocketAddr,
    socket: Arc<UdpSocket>,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Drop for StandInSrs {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl StandInSrs {
    /// Listen on a free loopback port.
    pub async fn start() -> Result<Self> {
        let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?);
        let addr = socket.local_addr()?;
        let state = Arc::new(Mutex::new(State {
            behaviour: SrsBehaviour::Answer,
            received: Vec::new(),
            sessions: Vec::new(),
            answers: HashMap::new(),
            responses: Vec::new(),
        }));
        let task = tokio::spawn(serve(Arc::clone(&socket), Arc::clone(&state)));
        Ok(Self {
            addr,
            socket,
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
        format!("sip:srs@{}", self.addr)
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
        let local = self.socket.local_addr()?;
        let branch = format!("z9hG4bKsrs{}", rand::random::<u32>());
        let bye = format!(
            "BYE {target} SIP/2.0\r\nVia: SIP/2.0/UDP {local};branch={branch}\r\n\
             Max-Forwards: 70\r\nFrom: {from}\r\nTo: {to}\r\nCall-ID: {call_id}\r\n\
             CSeq: 1 BYE\r\nContent-Length: 0\r\n\r\n",
            target = dialog.target,
            from = dialog.local,
            to = dialog.remote,
            call_id = session.call_id,
        );
        self.socket.send_to(bye.as_bytes(), dialog.peer).await?;
        session.ended = Some(Instant::now());
        Ok(())
    }

    /// The responses to the server's own requests so far: method and
    /// status.
    pub fn responses(&self) -> Vec<(String, u16)> {
        self.state.lock().unwrap().responses.clone()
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
    loop {
        let Ok((len, from)) = socket.recv_from(&mut buf).await else {
            return;
        };
        let datagram = Bytes::copy_from_slice(&buf[..len]);
        let Some(request) = sip_parse::parse_request(&datagram) else {
            if let Some(response) = sip_parse::parse_response(&datagram) {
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
            continue;
        };
        let local = socket.local_addr().unwrap_or(from);
        let answer = handle(&state, &request, local, from).await;
        if let Some(answer) = answer {
            let _ = socket.send_to(&answer, from).await;
        }
    }
}

/// The answer to `request`, if it gets one.
async fn handle(
    state: &Arc<Mutex<State>>,
    request: &Request,
    local: SocketAddr,
    peer: SocketAddr,
) -> Option<Vec<u8>> {
    let method = request.method().as_str().to_string();
    let headers: Vec<(String, String)> = request
        .headers()
        .iter()
        .map(|h| (h.name().to_string(), h.value().to_string()))
        .collect();
    let call_id = request.headers().get("Call-ID").unwrap_or("").to_string();
    let mut received = Received {
        method: method.clone(),
        call_id: call_id.clone(),
        headers,
        body: request.body().clone(),
        status: None,
    };
    let (status, answer) = match method.as_str() {
        "INVITE" => {
            let retransmitted = state.lock().unwrap().answers.get(&call_id).cloned();
            match retransmitted {
                Some(answer) => {
                    received.status = Some(status_of(&answer));
                    (None, Some(answer))
                }
                None => {
                    let behaviour = state.lock().unwrap().behaviour;
                    let tag = format!("srs{}", rand::random::<u32>());
                    match behaviour {
                        SrsBehaviour::Ignore => (None, None),
                        SrsBehaviour::Refuse(code) => {
                            (Some(code), Some(respond(request, code, None, local, &tag)))
                        }
                        SrsBehaviour::Answer => match take(request, peer, &tag).await {
                            Ok((session, sdp)) => {
                                state
                                    .lock()
                                    .unwrap()
                                    .sessions
                                    .push(Arc::new(tokio::sync::Mutex::new(session)));
                                (
                                    Some(200),
                                    Some(respond(request, 200, Some(&sdp), local, &tag)),
                                )
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "The stand-in SRS refused an INVITE");
                                (Some(488), Some(respond(request, 488, None, local, &tag)))
                            }
                        },
                    }
                }
            }
        }
        "ACK" => (None, None),
        "BYE" => {
            let sessions = state.lock().unwrap().sessions.clone();
            for session in sessions {
                let mut session = session.lock().await;
                if session.call_id == call_id && session.ended.is_none() {
                    session.ended = Some(Instant::now());
                }
            }
            (Some(200), Some(respond(request, 200, None, local, "")))
        }
        _ if state.lock().unwrap().behaviour == SrsBehaviour::Ignore => (None, None),
        _ => (Some(200), Some(respond(request, 200, None, local, ""))),
    };
    if let Some(status) = status {
        received.status = Some(status);
    }
    let mut state = state.lock().unwrap();
    if method == "INVITE" && status.is_some() {
        if let Some(answer) = &answer {
            state.answers.insert(call_id, answer.clone());
        }
    }
    state.received.push(received);
    answer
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
async fn take(request: &Request, peer: SocketAddr, tag: &str) -> Result<(SrsSession, String)> {
    let headers = request.headers();
    let requires = headers
        .get_all("Require")
        .flat_map(|v| v.split(','))
        .any(|t| t.trim().eq_ignore_ascii_case("siprec"));
    if !requires {
        return Err(anyhow!("no Require: siprec"));
    }
    let contact = headers.get("Contact").unwrap_or("");
    let params = contact.rsplit_once('>').map(|(_, p)| p).unwrap_or("");
    if !params.split(';').any(|p| p.trim() == "+sip.src") {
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
    let metadata_part = body
        .part_by_type(rfc7865::CONTENT_TYPE)
        .ok_or_else(|| anyhow!("no {} part", rfc7865::CONTENT_TYPE))?;
    let disposition = metadata_part.header("Content-Disposition").unwrap_or("");
    if !disposition.trim().starts_with("recording-session") {
        return Err(anyhow!("the metadata's disposition is {disposition:?}"));
    }
    let metadata_xml = String::from_utf8_lossy(metadata_part.body()).into_owned();
    let metadata = Metadata::parse(&metadata_xml).map_err(|e| anyhow!("the metadata: {e}"))?;

    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut streams = HashMap::new();
    let mut answer =
        format!("v=0\r\no=SRS 1 1 IN IP4 {loopback}\r\ns=-\r\nc=IN IP4 {loopback}\r\nt=0 0\r\n");
    for section in offer.split("\nm=").skip(1) {
        let mut lines = section.lines();
        let media_line = lines.next().unwrap_or("");
        let fields: Vec<&str> = media_line.split_whitespace().collect();
        if fields.first() != Some(&"audio") || fields.len() < 4 {
            return Err(anyhow!("a section that is not audio: {media_line:?}"));
        }
        let mut label = None;
        let mut sendonly = false;
        for line in lines {
            let line = line.trim();
            if let Some(l) = line.strip_prefix("a=label:") {
                label = Some(l.trim().to_string());
            }
            if line == "a=sendonly" {
                sendonly = true;
            }
        }
        let label = label.ok_or_else(|| anyhow!("a section without a label"))?;
        if !sendonly {
            return Err(anyhow!("section {label} is not sendonly"));
        }
        let leg = MediaLeg::open().await?;
        let formats = fields[3..].join(" ");
        answer.push_str(&format!(
            "m=audio {} {} {formats}\r\na=label:{label}\r\na=recvonly\r\n",
            leg.local_port, fields[2]
        ));
        if streams.insert(label.clone(), leg).is_some() {
            return Err(anyhow!("two sections labelled {label}"));
        }
    }
    if streams.is_empty() {
        return Err(anyhow!("no audio sections"));
    }
    let call_id = headers.get("Call-ID").unwrap_or("").to_string();
    let target = match (contact.find('<'), contact.find('>')) {
        (Some(open), Some(close)) if open < close => contact[open + 1..close].to_string(),
        _ => return Err(anyhow!("a Contact without a URI: {contact:?}")),
    };
    let dialog = SrsDialog {
        peer,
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
            dialog,
        },
        answer,
    ))
}

/// A response to `request`.
fn respond(
    request: &Request,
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
        out.push_str(&format!("Contact: <sip:srs@{local}>\r\n"));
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
