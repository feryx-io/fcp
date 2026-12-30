//! A recording client (SRC, RFC 7866): the node sends a recording server
//! (SRS) both sides of a call it anchors (`docs/SIPREC.md` §4.2).
//!
//! The node INVITEs the server from its own address with `Require: siprec`,
//! `+sip.src` on its Contact and a `multipart/mixed` body:
//!
//! - an SDP offer with two `sendonly` audio sections at ports the node
//!   bound for the forks, `a=label:1` for the caller's side (leg A) and
//!   `a=label:2` for the callee's (leg B), each in the codec its leg sends;
//! - RFC 7865 metadata naming the session, the two participants and which
//!   stream each sends.
//!
//! The answer says where each stream goes, and the forks start there.
//! [`SiprecSession::stop`] sends BYE and gives the ports back. Each leg's
//! packets are sent as they arrived, decrypted and before transcoding
//! (`fcp_media::fork`).

use crate::uac::SipUserAgentClient;
use chrono::Utc;
use fcp_media::fork::{ForkDestination, ForkedLeg};
use fcp_media::{MediaLeg, MediaManager};
use forge_siprec::rfc7865::{self, Metadata, Participant, TwoParty};
use sip_core::{BodyPart, MultipartBody};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

/// How long the server has to answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

/// The stream labels: the caller's side, then the callee's.
const LABELS: [&str; 2] = ["1", "2"];

/// Who is on the call, for the metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Party {
    /// A SIP or tel URI.
    pub aor: Option<String>,
    pub name: Option<String>,
}

/// What a recording session is of.
#[derive(Debug, Clone)]
pub struct Recorded {
    /// The call's media session.
    pub media_session: fcp_core::CallId,
    /// The caller (leg A) and the callee (leg B).
    pub caller: Party,
    pub callee: Party,
    /// The address the node's media is reached at.
    pub media_ip: IpAddr,
    /// The server's digest account, username and password, answered when
    /// it challenges the INVITE (`docs/SIPREC.md` §2.3).
    pub account: Option<(String, String)>,
}

/// Why a recording server did not take the call.
#[derive(Debug, thiserror::Error)]
pub enum SiprecError {
    #[error("the call's media: {0}")]
    Media(String),
    #[error("the INVITE could not be sent: {0}")]
    Send(String),
    #[error("the recording server did not answer")]
    Timeout,
    #[error("the recording server refused: {0}")]
    Refused(u16),
    #[error("the recording server's answer: {0}")]
    Answer(String),
    #[error("srtp = required and the server is not reached over TLS")]
    Plain,
}

/// A recording session up with a server. Shared: the call's hold and
/// transfers re-INVITE the server while the call goes on, and the session's
/// dialog and state are behind a lock.
pub struct SiprecSession {
    server: String,
    sip_call_id: String,
    media_session: fcp_core::CallId,
    live: tokio::sync::Mutex<Live>,
}

/// What changes through a session's life.
struct Live {
    dialog: sip_dialog::Dialog,
    forks: Vec<ForkedLeg>,
    ids: TwoParty,
    offer: SdpOffer,
    /// The streams are paused: the call is held.
    held: bool,
    /// The BYE is sent or received: nothing more goes to the server.
    over: bool,
}

impl std::fmt::Debug for SiprecSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiprecSession")
            .field("server", &self.server)
            .field("media_session", &self.media_session)
            .field("sip_call_id", &self.sip_call_id)
            .finish()
    }
}

impl SiprecSession {
    /// Offer `server` a recording of `call`; the session once it answers
    /// and the forks are sending. `secure`: the server is reached over TLS,
    /// and the streams are SRTP with keys of the session's own
    /// (`docs/SIPREC.md` §2.2).
    pub async fn start(
        uac: &SipUserAgentClient,
        media: &Arc<MediaManager>,
        server: &str,
        secure: bool,
        call: &Recorded,
    ) -> Result<Self, SiprecError> {
        let forks = media
            .fork_legs(&call.media_session)
            .await
            .map_err(|e| SiprecError::Media(e.to_string()))?;
        match Self::offer(uac, media, server, secure, call, &forks).await {
            Ok((dialog, ids, offer)) => {
                let sip_call_id = dialog.id().call_id().to_string();
                info!(
                    server,
                    sip_call_id = %sip_call_id,
                    media_session = %call.media_session,
                    srtp = secure,
                    "Recording to a SIPREC server"
                );
                Ok(Self {
                    server: server.to_string(),
                    sip_call_id,
                    media_session: call.media_session,
                    live: tokio::sync::Mutex::new(Live {
                        dialog,
                        forks,
                        ids,
                        offer,
                        held: false,
                        over: false,
                    }),
                })
            }
            Err(e) => {
                for fork in &forks {
                    let _ = media.remove_fork(&call.media_session, fork.fork).await;
                }
                Err(e)
            }
        }
    }

    async fn offer(
        uac: &SipUserAgentClient,
        media: &Arc<MediaManager>,
        server: &str,
        secure: bool,
        call: &Recorded,
        forks: &[ForkedLeg],
    ) -> Result<(sip_dialog::Dialog, TwoParty, SdpOffer), SiprecError> {
        let party = |p: &Party| Participant {
            id: rfc7865::new_id(),
            aor: p.aor.clone(),
            name: p.name.clone(),
        };
        let (metadata, ids) = Metadata::two_party(
            Utc::now(),
            None,
            party(&call.caller),
            party(&call.callee),
            LABELS[0],
            LABELS[1],
        );
        // A key per stream, named only over TLS.
        let mut keys = Vec::with_capacity(forks.len());
        for _ in forks {
            keys.push(if secure {
                let (material, inline) = fcp_media::sdp::generate_srtp_key_material()
                    .map_err(|e| SiprecError::Media(e.to_string()))?;
                Some(StreamKey { material, inline })
            } else {
                None
            });
        }
        let offer = SdpOffer {
            ip: call.media_ip,
            session: rand::random::<u32>() >> 1,
            version: 1,
            keys,
        };
        let sdp = offer.sdp(forks, false);
        let body = MultipartBody::mixed()
            .with_part(BodyPart::new("application/sdp", sdp.into_bytes()).map_err(send)?)
            .with_part(metadata_part(&metadata)?);
        let mut headers = sip_core::Headers::new();
        headers.push("Require", "siprec").map_err(send)?;
        headers.push("Accept", ACCEPT).map_err(send)?;
        let options = sip_uac::InviteOptions {
            body: Some(sip_uac::InviteBody::multipart(&body)),
            extra_headers: headers,
            contact_params: Some(";+sip.src".into()),
            credentials: call.account.clone(),
            ..Default::default()
        };
        let handle = tokio::time::timeout(ANSWER_TIMEOUT, uac.invite_with_options(server, options))
            .await
            .map_err(|_| SiprecError::Timeout)?
            .map_err(|e| SiprecError::Send(e.to_string()))?;
        let response = tokio::time::timeout(ANSWER_TIMEOUT, handle.await_final())
            .await
            .map_err(|_| SiprecError::Timeout)?
            .map_err(|e| SiprecError::Send(e.to_string()))?;
        let code = response.start_line().code();
        if !(200..300).contains(&code) {
            return Err(SiprecError::Refused(code));
        }
        let dialog = handle.dialog.read().await.clone();
        let answered = match answered_destinations(&response, forks, &offer) {
            Ok(answered) => answered,
            Err(e) => {
                let _ = uac.bye(&dialog).await;
                return Err(SiprecError::Answer(e));
            }
        };
        for (fork, to) in answered {
            if let Err(e) = media.connect_fork(&call.media_session, fork, to).await {
                let _ = uac.bye(&dialog).await;
                return Err(SiprecError::Media(e.to_string()));
            }
        }
        Ok((dialog, ids, offer))
    }

    /// The server this session records to.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// The media session the forks are on.
    pub fn media_session(&self) -> fcp_core::CallId {
        self.media_session
    }

    /// The recording dialog's Call-ID.
    pub fn sip_call_id(&self) -> String {
        self.sip_call_id.clone()
    }

    /// The RFC 7865 ids of the session and its participants now.
    pub async fn ids(&self) -> TwoParty {
        self.live.lock().await.ids.clone()
    }

    /// What each fork has sent: the caller's side, then the callee's.
    pub async fn counters(&self, media: &MediaManager) -> Vec<fcp_media::fork::ForkCounters> {
        let forks = self.live.lock().await.forks.clone();
        let mut out = Vec::with_capacity(forks.len());
        for fork in &forks {
            out.push(
                media
                    .fork_counters(&self.media_session, fork.fork)
                    .await
                    .unwrap_or_default(),
            );
        }
        out
    }

    /// The call was held or resumed (`docs/SIPREC.md` §2): held, the
    /// forks stop and the server is told the streams are `inactive`, so it
    /// does not take the quiet for lost media; resumed, the server is told
    /// they send again and then they do. Hold music is never recorded: the
    /// forks carry what the parties send. Nothing when already so.
    pub async fn set_held(
        &self,
        uac: &SipUserAgentClient,
        media: &MediaManager,
        held: bool,
    ) -> Result<(), SiprecError> {
        let mut live = self.live.lock().await;
        if live.over || live.held == held {
            return Ok(());
        }
        live.held = held;
        if held {
            self.pause(media, &live.forks, true).await;
        }
        let sdp = live.next_sdp();
        let sent = self
            .reinvite(uac, &mut live, sip_uac::InviteBody::sdp(sdp))
            .await;
        if !held {
            // Sent again either way: a server that refused the re-INVITE
            // still has the session it agreed to.
            self.pause(media, &live.forks, false).await;
        }
        match &sent {
            Ok(()) => {
                info!(server = %self.server, held, "The recording server was told of the hold")
            }
            Err(e) => warn!(server = %self.server, held, error = %e,
                "The recording server was not told of the hold"),
        }
        sent
    }

    /// A transfer, a retrieve or a pickup put a new party on `leg`
    /// (`docs/SIPREC.md` §2): the session goes on, and the server is sent
    /// a partial update — the party who left, the one who joined with the
    /// leg's stream — and the stream's codec as it is now.
    pub async fn party_replaced(
        &self,
        uac: &SipUserAgentClient,
        media: &MediaManager,
        leg: MediaLeg,
        joining: Party,
    ) -> Result<(), SiprecError> {
        let mut live = self.live.lock().await;
        if live.over {
            return Ok(());
        }
        // The new party's leg may speak another codec.
        if let Ok(codecs) = media.leg_codecs(&self.media_session).await {
            for fork in live.forks.iter_mut() {
                if let Some(codec) = codecs.iter().find(|c| c.leg == fork.leg) {
                    fork.take_codec(codec);
                }
            }
        }
        let joining = Participant {
            id: rfc7865::new_id(),
            aor: joining.aor,
            name: joining.name,
        };
        let joining_id = joining.id.clone();
        let leaving = match leg {
            MediaLeg::A => live.ids.caller.0.clone(),
            MediaLeg::B => live.ids.callee.0.clone(),
        };
        let update = Metadata::replaced(&live.ids, Utc::now(), &leaving, joining);
        let sdp = live.next_sdp();
        let body = MultipartBody::mixed()
            .with_part(BodyPart::new("application/sdp", sdp.into_bytes()).map_err(send)?)
            .with_part(metadata_part(&update)?);
        let sent = self
            .reinvite(uac, &mut live, sip_uac::InviteBody::multipart(&body))
            .await;
        // The ids follow the call whatever the server said: the next update
        // names who is on it.
        match leg {
            MediaLeg::A => live.ids.caller.0 = joining_id,
            MediaLeg::B => live.ids.callee.0 = joining_id,
        }
        match &sent {
            Ok(()) => {
                info!(server = %self.server, ?leg, "The recording server was told of a new party")
            }
            Err(e) => warn!(server = %self.server, ?leg, error = %e,
                "The recording server was not told of a new party"),
        }
        sent
    }

    async fn pause(&self, media: &MediaManager, forks: &[ForkedLeg], paused: bool) {
        for fork in forks {
            if let Err(e) = media
                .pause_fork(&self.media_session, fork.fork, paused)
                .await
            {
                warn!(server = %self.server, paused, error = %e, "A recording fork did not pause");
            }
        }
    }

    /// Send the server a re-INVITE in the session's dialog.
    async fn reinvite(
        &self,
        uac: &SipUserAgentClient,
        live: &mut Live,
        body: sip_uac::InviteBody,
    ) -> Result<(), SiprecError> {
        let request = reinvite_request(&live.dialog, body).map_err(send)?;
        let response = tokio::time::timeout(
            ANSWER_TIMEOUT,
            uac.inner().send_in_dialog_invite(&mut live.dialog, request),
        )
        .await
        .map_err(|_| SiprecError::Timeout)?
        .map_err(|e| SiprecError::Send(e.to_string()))?;
        let code = response.start_line().code();
        if !(200..300).contains(&code) {
            return Err(SiprecError::Refused(code));
        }
        Ok(())
    }

    /// End the recording: BYE to the server, the forks' ports back.
    pub async fn stop(&self, uac: &SipUserAgentClient, media: &MediaManager) {
        let mut live = self.live.lock().await;
        if live.over {
            return;
        }
        live.over = true;
        self.remove_forks(media, &live.forks).await;
        match tokio::time::timeout(Duration::from_secs(5), uac.bye(&live.dialog)).await {
            Ok(Ok(_)) => info!(server = %self.server, "SIPREC recording ended"),
            Ok(Err(e)) => warn!(server = %self.server, error = %e, "The recording BYE failed"),
            Err(_) => warn!(server = %self.server, "The recording server did not answer BYE"),
        }
    }

    /// The server ended the recording (its BYE, already answered): the
    /// forks' ports back, nothing sent.
    pub async fn ended_by_server(&self, media: &MediaManager) {
        let mut live = self.live.lock().await;
        if live.over {
            return;
        }
        live.over = true;
        self.remove_forks(media, &live.forks).await;
        info!(server = %self.server, "The recording server ended the SIPREC recording");
    }

    async fn remove_forks(&self, media: &MediaManager, forks: &[ForkedLeg]) {
        for fork in forks {
            if let Err(e) = media.remove_fork(&self.media_session, fork.fork).await {
                warn!(server = %self.server, error = %e, "A recording fork was not removed");
            }
        }
    }
}

impl Live {
    /// The session's SDP again, its version one higher (RFC 3264 §8).
    fn next_sdp(&mut self) -> String {
        self.offer.version += 1;
        self.offer.sdp(&self.forks, self.held)
    }
}

/// What the recording client accepts in an answer.
const ACCEPT: &str =
    "application/sdp, application/rs-metadata+xml, application/rs-metadata-request";

/// A metadata document as a body part.
fn metadata_part(metadata: &Metadata) -> Result<BodyPart, SiprecError> {
    BodyPart::new(rfc7865::CONTENT_TYPE, metadata.to_xml().into_bytes())
        .and_then(|p| p.with_header("Content-Disposition", "recording-session"))
        .map_err(send)
}

/// A re-INVITE in `dialog` carrying `body`: the route, CSeq and transport
/// are the UAC's (`send_in_dialog_invite`), the Contact keeps `+sip.src`.
fn reinvite_request(
    dialog: &sip_dialog::Dialog,
    body: sip_uac::InviteBody,
) -> Result<sip_core::Request, String> {
    let e = |e: sip_core::HeaderError| e.to_string();
    let mut headers = sip_core::Headers::new();
    let branch = format!("z9hG4bK{:016x}", rand::random::<u64>());
    headers
        .push("Via", format!("SIP/2.0/UDP placeholder;branch={branch}"))
        .map_err(e)?;
    headers
        .push(
            "From",
            format!(
                "<{}>;tag={}",
                dialog.local_uri().as_str(),
                dialog.id().local_tag()
            ),
        )
        .map_err(e)?;
    headers
        .push(
            "To",
            format!(
                "<{}>;tag={}",
                dialog.remote_uri().as_str(),
                dialog.id().remote_tag()
            ),
        )
        .map_err(e)?;
    headers.push("Call-ID", dialog.id().call_id()).map_err(e)?;
    headers.push("CSeq", "1 INVITE").map_err(e)?;
    headers
        .push("Contact", "<sip:fcp@placeholder>;+sip.src")
        .map_err(e)?;
    headers.push("Max-Forwards", "70").map_err(e)?;
    headers.push("Accept", ACCEPT).map_err(e)?;
    headers
        .push("Content-Type", &body.content_type)
        .map_err(e)?;
    headers
        .push("Content-Length", body.bytes.len().to_string())
        .map_err(e)?;
    sip_core::Request::new(
        sip_core::RequestLine::new(sip_core::Method::Invite, dialog.remote_target().clone()),
        headers,
        body.bytes.clone(),
    )
    .map_err(|e| e.to_string())
}

impl SiprecError {
    /// Whether the server looks down (it did not answer, could not be
    /// reached, or said it is unavailable), rather than refusing this call.
    pub fn server_down(&self) -> bool {
        match self {
            SiprecError::Send(_) | SiprecError::Timeout => true,
            SiprecError::Refused(code) => *code >= 500,
            SiprecError::Media(_) | SiprecError::Answer(_) | SiprecError::Plain => false,
        }
    }
}

/// A stream's SRTP key: the forks' own, named in the offer's `a=crypto`.
#[derive(Debug, Clone)]
struct StreamKey {
    material: forge_rtp::srtp::SrtpKeyMaterial,
    inline: String,
}

/// The session's SDP as the node offers it: the same `o=` session with a
/// version per change, and the same keys throughout.
#[derive(Debug, Clone)]
pub struct SdpOffer {
    pub ip: IpAddr,
    pub session: u32,
    pub version: u32,
    keys: Vec<Option<StreamKey>>,
}

impl SdpOffer {
    /// A plain offer, for tests and anything that sends no keys.
    pub fn plain(ip: IpAddr) -> Self {
        Self {
            ip,
            session: 1,
            version: 1,
            keys: Vec::new(),
        }
    }

    /// The SDP: one section per fork, labelled, in its leg's codec, `RTP/SAVP`
    /// with the stream's key when there is one; `inactive` while held, else
    /// `sendonly`.
    pub fn sdp(&self, forks: &[ForkedLeg], held: bool) -> String {
        let ip = self.ip;
        let family = if ip.is_ipv6() { "IP6" } else { "IP4" };
        let mut sdp = format!(
            "v=0\r\no=FCP {} {} IN {family} {ip}\r\ns=SIPREC\r\nc=IN {family} {ip}\r\nt=0 0\r\n",
            self.session, self.version
        );
        let direction = if held { "inactive" } else { "sendonly" };
        for (index, (fork, label)) in forks.iter().zip(LABELS).enumerate() {
            let key = self.keys.get(index).and_then(Option::as_ref);
            let events = fork.telephone_event != fork.payload_type;
            let formats = if events {
                format!("{} {}", fork.payload_type, fork.telephone_event)
            } else {
                fork.payload_type.to_string()
            };
            let proto = if key.is_some() { "RTP/SAVP" } else { "RTP/AVP" };
            sdp.push_str(&format!("m=audio {} {proto} {formats}\r\n", fork.port));
            sdp.push_str(&format!(
                "a=rtpmap:{} {}\r\n",
                fork.payload_type, fork.rtpmap
            ));
            if events {
                sdp.push_str(&format!(
                    "a=rtpmap:{} telephone-event/{}\r\na=fmtp:{} 0-16\r\n",
                    fork.telephone_event, fork.clock_rate, fork.telephone_event
                ));
            }
            if let Some(key) = key {
                sdp.push_str(&format!(
                    "a=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:{}\r\n",
                    key.inline
                ));
            }
            sdp.push_str(&format!("a=label:{label}\r\na={direction}\r\n"));
        }
        sdp
    }
}

/// Where each fork goes, from the server's answer, with its key when the
/// stream is SRTP.
fn answered_destinations<'f>(
    response: &sip_core::Response,
    forks: &'f [ForkedLeg],
    offer: &SdpOffer,
) -> Result<Vec<(&'f ForkedLeg, ForkDestination)>, String> {
    let content_type = response
        .headers()
        .get("Content-Type")
        .unwrap_or("application/sdp")
        .to_string();
    let sdp = answer_sdp(&content_type, response.body())?;
    let streams = destinations(&sdp)?;
    forks
        .iter()
        .zip(LABELS)
        .enumerate()
        .map(|(index, (fork, label))| {
            let stream = pick_stream(&streams, label, index)
                .ok_or_else(|| format!("no stream {label} in the answer"))?;
            let mut to = stream
                .to
                .clone()
                .ok_or_else(|| format!("no stream {label} in the answer"))?;
            match offer.keys.get(index).and_then(Option::as_ref) {
                // RFC 4568 §7.1.2: an SRTP offer is answered SRTP or refused.
                Some(_) if !stream.secure => {
                    return Err(format!("stream {label} answered plain RTP to SRTP"))
                }
                Some(key) => to.srtp = Some(key.material.clone()),
                None if stream.secure => {
                    return Err(format!("stream {label} answered SRTP to plain RTP"))
                }
                None => {}
            }
            Ok((fork, to))
        })
        .collect()
}

fn send(e: impl std::fmt::Display) -> SiprecError {
    SiprecError::Send(e.to_string())
}

/// The SDP of an answer: the body, or its `application/sdp` part.
fn answer_sdp(content_type: &str, body: &[u8]) -> Result<String, String> {
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if media_type.starts_with("multipart/") {
        let parsed = MultipartBody::parse(content_type, body).map_err(|e| e.to_string())?;
        let part = parsed
            .part_by_type("application/sdp")
            .ok_or("no SDP in the answer")?;
        Ok(String::from_utf8_lossy(part.body()).into_owned())
    } else if media_type == "application/sdp" {
        Ok(String::from_utf8_lossy(body).into_owned())
    } else {
        Err(format!("an answer of {media_type}"))
    }
}

/// An answered audio section: its label, and where it is received, or
/// `None` when it was refused (port 0) or sends only.
#[derive(Debug, Clone)]
struct Answered {
    label: Option<String>,
    to: Option<ForkDestination>,
    /// `RTP/SAVP` (or another secure profile).
    secure: bool,
}

/// Each audio section of an answer, in order.
fn destinations(sdp: &str) -> Result<Vec<Answered>, String> {
    struct Section {
        port: u16,
        address: Option<IpAddr>,
        label: Option<String>,
        rtcp: Option<u16>,
        receives: bool,
        audio: bool,
        secure: bool,
    }
    let mut session_address = None;
    let mut session_receives = true;
    let mut sections: Vec<Section> = Vec::new();
    for line in sdp.lines().map(str::trim) {
        let (kind, value) = match line.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        match kind {
            "m" => {
                let mut fields = value.split_whitespace();
                let media = fields.next().unwrap_or("");
                let port = fields
                    .next()
                    .and_then(|p| p.split('/').next())
                    .and_then(|p| p.parse().ok())
                    .ok_or_else(|| format!("a media line {value:?}"))?;
                let proto = fields.next().unwrap_or("");
                sections.push(Section {
                    port,
                    address: None,
                    label: None,
                    rtcp: None,
                    receives: session_receives,
                    audio: media == "audio",
                    secure: proto.to_ascii_uppercase().contains("SAVP"),
                });
            }
            "c" => {
                let address = value
                    .split_whitespace()
                    .nth(2)
                    .and_then(|a| a.split('/').next())
                    .and_then(|a| a.parse().ok())
                    .ok_or_else(|| format!("a connection line {value:?}"))?;
                match sections.last_mut() {
                    Some(s) => s.address = Some(address),
                    None => session_address = Some(address),
                }
            }
            "a" => {
                let (name, arg) = value.split_once(':').unwrap_or((value, ""));
                let direction = match name {
                    "sendonly" | "inactive" => Some(false),
                    "recvonly" | "sendrecv" => Some(true),
                    _ => None,
                };
                match sections.last_mut() {
                    Some(s) => match (name, direction) {
                        (_, Some(receives)) => s.receives = receives,
                        ("label", _) => s.label = Some(arg.trim().to_string()),
                        ("rtcp", _) => {
                            s.rtcp = arg.split_whitespace().next().and_then(|p| p.parse().ok())
                        }
                        _ => {}
                    },
                    None => {
                        if let Some(receives) = direction {
                            session_receives = receives;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    sections
        .into_iter()
        .filter(|s| s.audio)
        .map(|s| {
            let address = s.address.or(session_address);
            let to = match address {
                Some(ip) if s.port != 0 && s.receives && !ip.is_unspecified() => {
                    Some(ForkDestination {
                        rtp: SocketAddr::new(ip, s.port),
                        rtcp: s.rtcp.map(|p| SocketAddr::new(ip, p)),
                        srtp: None,
                    })
                }
                Some(_) => None,
                None if s.port == 0 => None,
                None => return Err("an audio section with no address".into()),
            };
            Ok(Answered {
                label: s.label,
                to,
                secure: s.secure,
            })
        })
        .collect()
}

/// Where stream `label` goes: the section with that label, or else the
/// section in its place (RFC 3264 §6: an answer's sections are the offer's,
/// in order).
fn pick_stream<'s>(streams: &'s [Answered], label: &str, index: usize) -> Option<&'s Answered> {
    let by_label = streams.iter().find(|s| s.label.as_deref() == Some(label));
    by_label.or_else(|| streams.get(index))
}

/// A node's SIPREC counts for its `/metrics` (`docs/SIPREC.md` §4.5):
/// sessions up now, sessions started and ended, servers' refusals, calls
/// no server took, and packets forked.
#[derive(Debug, Default)]
pub struct SiprecCounters {
    up: std::sync::atomic::AtomicU64,
    started: std::sync::atomic::AtomicU64,
    ended_by_node: std::sync::atomic::AtomicU64,
    ended_by_server: std::sync::atomic::AtomicU64,
    refused: std::sync::atomic::AtomicU64,
    unrecorded: std::sync::atomic::AtomicU64,
    packets: std::sync::atomic::AtomicU64,
}

impl SiprecCounters {
    /// The process's counters.
    pub fn global() -> &'static SiprecCounters {
        static COUNTERS: std::sync::OnceLock<SiprecCounters> = std::sync::OnceLock::new();
        COUNTERS.get_or_init(SiprecCounters::default)
    }

    /// A server took a call.
    pub fn started(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        self.started.fetch_add(1, Relaxed);
        self.up.fetch_add(1, Relaxed);
    }

    /// A session ended, by the node or by its server, having forked
    /// `packets`.
    pub fn ended(&self, by_server: bool, packets: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        let mut up = self.up.load(Relaxed);
        while up > 0 {
            match self.up.compare_exchange_weak(up, up - 1, Relaxed, Relaxed) {
                Ok(_) => break,
                Err(now) => up = now,
            }
        }
        if by_server {
            self.ended_by_server.fetch_add(1, Relaxed);
        } else {
            self.ended_by_node.fetch_add(1, Relaxed);
        }
        self.packets.fetch_add(packets, Relaxed);
    }

    /// A server did not take a call.
    pub fn refused(&self) {
        self.refused
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// No server took a call that was to be recorded to one.
    pub fn unrecorded(&self) {
        self.unrecorded
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Sessions up now.
    pub fn up(&self) -> u64 {
        self.up.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Prometheus text; `labels` (`node="…"`) prepended to each series'.
    pub fn prometheus(&self, labels: &str) -> String {
        use std::sync::atomic::Ordering::Relaxed;
        let sep = if labels.is_empty() { "" } else { "," };
        format!(
            "# HELP fcp_siprec_sessions_up SIPREC sessions up on this node.\n\
             # TYPE fcp_siprec_sessions_up gauge\n\
             fcp_siprec_sessions_up{{{labels}}} {up}\n\
             # HELP fcp_siprec_sessions_started_total SIPREC sessions a recording server took.\n\
             # TYPE fcp_siprec_sessions_started_total counter\n\
             fcp_siprec_sessions_started_total{{{labels}}} {started}\n\
             # HELP fcp_siprec_sessions_ended_total SIPREC sessions ended, by who ended them.\n\
             # TYPE fcp_siprec_sessions_ended_total counter\n\
             fcp_siprec_sessions_ended_total{{{labels}{sep}by=\"node\"}} {by_node}\n\
             fcp_siprec_sessions_ended_total{{{labels}{sep}by=\"server\"}} {by_server}\n\
             # HELP fcp_siprec_refusals_total Times a recording server did not take a call.\n\
             # TYPE fcp_siprec_refusals_total counter\n\
             fcp_siprec_refusals_total{{{labels}}} {refused}\n\
             # HELP fcp_siprec_failures_total Calls to be recorded to SIPREC that no server took.\n\
             # TYPE fcp_siprec_failures_total counter\n\
             fcp_siprec_failures_total{{{labels}}} {unrecorded}\n\
             # HELP fcp_siprec_fork_packets_total Packets forked to recording servers, by ended sessions.\n\
             # TYPE fcp_siprec_fork_packets_total counter\n\
             fcp_siprec_fork_packets_total{{{labels}}} {packets}\n",
            up = self.up.load(Relaxed),
            started = self.started.load(Relaxed),
            by_node = self.ended_by_node.load(Relaxed),
            by_server = self.ended_by_server.load(Relaxed),
            refused = self.refused.load(Relaxed),
            unrecorded = self.unrecorded.load(Relaxed),
            packets = self.packets.load(Relaxed),
        )
    }
}

#[cfg(test)]
fn pick(streams: &[Answered], label: &str, index: usize) -> Option<ForkDestination> {
    pick_stream(streams, label, index).and_then(|s| s.to.clone())
}

/// The leg a stream label records.
pub fn leg_of(label: &str) -> Option<MediaLeg> {
    match label {
        "1" => Some(MediaLeg::A),
        "2" => Some(MediaLeg::B),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fork(leg: MediaLeg, port: u16, pt: u8) -> ForkedLeg {
        ForkedLeg {
            fork: port as u64,
            leg,
            port,
            payload_type: pt,
            rtpmap: if pt == 0 { "PCMU/8000" } else { "PCMA/8000" }.into(),
            clock_rate: 8000,
            telephone_event: 101,
        }
    }

    #[test]
    fn the_offer_labels_each_leg_in_its_own_codec() {
        let sdp = SdpOffer::plain("192.0.2.10".parse().unwrap()).sdp(
            &[fork(MediaLeg::A, 40000, 0), fork(MediaLeg::B, 40002, 8)],
            false,
        );
        let sections: Vec<&str> = sdp.split("m=audio").skip(1).collect();
        assert_eq!(sections.len(), 2, "{sdp}");
        assert!(sections[0].starts_with(" 40000 RTP/AVP 0 101\r\n"), "{sdp}");
        assert!(sections[0].contains("a=rtpmap:0 PCMU/8000"), "{sdp}");
        assert!(sections[0].contains("a=label:1\r\na=sendonly"), "{sdp}");
        assert!(sections[1].starts_with(" 40002 RTP/AVP 8 101\r\n"), "{sdp}");
        assert!(sections[1].contains("a=label:2"), "{sdp}");
        assert!(sdp.contains("c=IN IP4 192.0.2.10"), "{sdp}");
        assert!(!sdp.contains("a=crypto"), "{sdp}");
    }

    #[test]
    fn an_answer_is_read_by_label_and_in_order() {
        let answer = "v=0\r\no=SRS 1 1 IN IP4 198.51.100.7\r\ns=-\r\nc=IN IP4 198.51.100.7\r\nt=0 0\r\n\
            m=audio 30002 RTP/AVP 8\r\na=label:2\r\na=recvonly\r\n\
            m=audio 30000 RTP/AVP 0\r\nc=IN IP4 198.51.100.8\r\na=label:1\r\na=rtcp:30009\r\na=recvonly\r\n";
        let streams = destinations(answer).unwrap();
        let caller = pick(&streams, "1", 0).unwrap();
        assert_eq!(caller.rtp, "198.51.100.8:30000".parse().unwrap());
        assert_eq!(caller.rtcp, Some("198.51.100.8:30009".parse().unwrap()));
        let callee = pick(&streams, "2", 1).unwrap();
        assert_eq!(callee.rtp, "198.51.100.7:30002".parse().unwrap());

        // No labels: the sections in the offer's order.
        let unlabelled = "v=0\r\nc=IN IP4 198.51.100.7\r\nt=0 0\r\n\
            m=audio 30000 RTP/AVP 0\r\nm=audio 30002 RTP/AVP 8\r\n";
        let streams = destinations(unlabelled).unwrap();
        assert_eq!(pick(&streams, "2", 1).unwrap().rtp.port(), 30002);
    }

    #[test]
    fn a_refused_or_sending_stream_goes_nowhere() {
        let answer = "v=0\r\nc=IN IP4 198.51.100.7\r\nt=0 0\r\n\
            m=audio 0 RTP/AVP 0\r\na=label:1\r\n\
            m=audio 30002 RTP/AVP 8\r\na=label:2\r\na=sendonly\r\n";
        let streams = destinations(answer).unwrap();
        assert!(pick(&streams, "1", 0).is_none());
        assert!(pick(&streams, "2", 1).is_none());
    }

    fn keyed(ip: &str) -> SdpOffer {
        let mut offer = SdpOffer::plain(ip.parse().unwrap());
        offer.keys = (0..2)
            .map(|_| {
                let (material, inline) = fcp_media::sdp::generate_srtp_key_material().unwrap();
                Some(StreamKey { material, inline })
            })
            .collect();
        offer
    }

    #[test]
    fn an_offer_over_tls_keys_each_stream_and_a_held_one_is_inactive() {
        let mut offer = keyed("192.0.2.10");
        let forks = [fork(MediaLeg::A, 40000, 0), fork(MediaLeg::B, 40002, 8)];
        let sdp = offer.sdp(&forks, false);
        let sections: Vec<&str> = sdp.split("m=audio").skip(1).collect();
        for (section, key) in sections.iter().zip(&offer.keys) {
            assert!(section.contains(" RTP/SAVP "), "{sdp}");
            let inline = &key.as_ref().unwrap().inline;
            assert!(
                section.contains(&format!(
                    "a=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:{inline}"
                )),
                "{sdp}"
            );
            assert!(section.contains("a=sendonly"), "{sdp}");
        }
        assert_ne!(
            offer.keys[0].as_ref().unwrap().inline,
            offer.keys[1].as_ref().unwrap().inline
        );

        // Held: the same session, a later version, the same keys, inactive.
        offer.version += 1;
        let held = offer.sdp(&forks, true);
        assert!(
            held.contains(&format!("o=FCP {} 2 IN IP4", offer.session)),
            "{held}"
        );
        assert_eq!(held.matches("a=inactive").count(), 2, "{held}");
        assert!(!held.contains("a=sendonly"), "{held}");
        assert_eq!(held.matches("a=crypto").count(), 2, "{held}");
    }

    fn answer(sdp: &str) -> sip_core::Response {
        let mut headers = sip_core::Headers::new();
        headers.push("Content-Type", "application/sdp").unwrap();
        sip_core::Response::new(
            sip_core::StatusLine::new(200, "OK").unwrap(),
            headers,
            bytes::Bytes::copy_from_slice(sdp.as_bytes()),
        )
        .unwrap()
    }

    #[test]
    fn an_srtp_stream_must_be_answered_srtp_and_a_plain_one_plain() {
        let forks = [fork(MediaLeg::A, 40000, 0), fork(MediaLeg::B, 40002, 8)];
        let secure = "v=0\r\nc=IN IP4 198.51.100.7\r\nt=0 0\r\n\
            m=audio 30000 RTP/SAVP 0\r\na=label:1\r\na=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:x\r\na=recvonly\r\n\
            m=audio 30002 RTP/SAVP 8\r\na=label:2\r\na=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:y\r\na=recvonly\r\n";
        let plain = secure.replace("RTP/SAVP", "RTP/AVP");

        let offer = keyed("192.0.2.10");
        let answered = answered_destinations(&answer(secure), &forks, &offer).unwrap();
        assert!(answered.iter().all(|(_, to)| to.srtp.is_some()));
        let refused = answered_destinations(&answer(&plain), &forks, &offer).unwrap_err();
        assert!(refused.contains("plain RTP to SRTP"), "{refused}");

        let offer = SdpOffer::plain("192.0.2.10".parse().unwrap());
        let answered = answered_destinations(&answer(&plain), &forks, &offer).unwrap();
        assert!(answered.iter().all(|(_, to)| to.srtp.is_none()));
        assert!(answered_destinations(&answer(secure), &forks, &offer).is_err());
    }

    #[test]
    fn a_multipart_answer_gives_its_sdp() {
        let body = MultipartBody::mixed()
            .with_part(BodyPart::new("application/sdp", "v=0\r\n").unwrap())
            .with_part(BodyPart::new(rfc7865::CONTENT_TYPE, "<recording/>").unwrap());
        let sdp = answer_sdp(&body.content_type(), &body.to_bytes()).unwrap();
        assert_eq!(sdp, "v=0\r\n");
        assert!(answer_sdp("text/plain", b"x").is_err());
    }
}
