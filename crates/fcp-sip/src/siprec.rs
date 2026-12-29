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
}

/// A recording session up with a server.
pub struct SiprecSession {
    server: String,
    media_session: fcp_core::CallId,
    dialog: sip_dialog::Dialog,
    forks: Vec<ForkedLeg>,
    ids: TwoParty,
}

impl std::fmt::Debug for SiprecSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiprecSession")
            .field("server", &self.server)
            .field("media_session", &self.media_session)
            .field("sip_call_id", &self.dialog.id().call_id())
            .finish()
    }
}

impl SiprecSession {
    /// Offer `server` a recording of `call`; the session once it answers
    /// and the forks are sending.
    pub async fn start(
        uac: &SipUserAgentClient,
        media: &Arc<MediaManager>,
        server: &str,
        call: &Recorded,
    ) -> Result<Self, SiprecError> {
        let forks = media
            .fork_legs(&call.media_session)
            .await
            .map_err(|e| SiprecError::Media(e.to_string()))?;
        match Self::offer(uac, media, server, call, &forks).await {
            Ok((dialog, ids)) => {
                info!(
                    server,
                    sip_call_id = %dialog.id().call_id(),
                    media_session = %call.media_session,
                    "Recording to a SIPREC server"
                );
                Ok(Self {
                    server: server.to_string(),
                    media_session: call.media_session,
                    dialog,
                    forks,
                    ids,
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
        call: &Recorded,
        forks: &[ForkedLeg],
    ) -> Result<(sip_dialog::Dialog, TwoParty), SiprecError> {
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
        let sdp = offer_sdp(call.media_ip, forks);
        let body = MultipartBody::mixed()
            .with_part(BodyPart::new("application/sdp", sdp.into_bytes()).map_err(send)?)
            .with_part(
                BodyPart::new(rfc7865::CONTENT_TYPE, metadata.to_xml().into_bytes())
                    .and_then(|p| p.with_header("Content-Disposition", "recording-session"))
                    .map_err(send)?,
            );
        let mut headers = sip_core::Headers::new();
        headers.push("Require", "siprec").map_err(send)?;
        headers
            .push(
                "Accept",
                "application/sdp, application/rs-metadata+xml, application/rs-metadata-request",
            )
            .map_err(send)?;
        let options = sip_uac::InviteOptions {
            body: Some(sip_uac::InviteBody::multipart(&body)),
            extra_headers: headers,
            contact_params: Some(";+sip.src".into()),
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
        let content_type = response
            .headers()
            .get("Content-Type")
            .unwrap_or("application/sdp")
            .to_string();
        let answered = answer_sdp(&content_type, response.body())
            .and_then(|sdp| destinations(&sdp))
            .and_then(|streams| {
                forks
                    .iter()
                    .zip(LABELS)
                    .zip(0..)
                    .map(|((fork, label), index)| {
                        pick(&streams, label, index)
                            .map(|to| (fork, to))
                            .ok_or_else(|| format!("no stream {label} in the answer"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            });
        let answered = match answered {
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
        Ok((dialog, ids))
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
        self.dialog.id().call_id().to_string()
    }

    /// The RFC 7865 ids of the session and its participants.
    pub fn ids(&self) -> &TwoParty {
        &self.ids
    }

    /// What each fork has sent: the caller's side, then the callee's.
    pub async fn counters(&self, media: &MediaManager) -> Vec<fcp_media::fork::ForkCounters> {
        let mut out = Vec::with_capacity(self.forks.len());
        for fork in &self.forks {
            out.push(
                media
                    .fork_counters(&self.media_session, fork.fork)
                    .await
                    .unwrap_or_default(),
            );
        }
        out
    }

    /// End the recording: BYE to the server, the forks' ports back.
    pub async fn stop(self, uac: &SipUserAgentClient, media: &MediaManager) {
        self.remove_forks(media).await;
        match tokio::time::timeout(Duration::from_secs(5), uac.bye(&self.dialog)).await {
            Ok(Ok(_)) => info!(server = %self.server, "SIPREC recording ended"),
            Ok(Err(e)) => warn!(server = %self.server, error = %e, "The recording BYE failed"),
            Err(_) => warn!(server = %self.server, "The recording server did not answer BYE"),
        }
    }
}

impl SiprecSession {
    /// The server ended the recording (its BYE, already answered): the
    /// forks' ports back, nothing sent.
    pub async fn ended_by_server(self, media: &MediaManager) {
        self.remove_forks(media).await;
        info!(server = %self.server, "The recording server ended the SIPREC recording");
    }

    async fn remove_forks(&self, media: &MediaManager) {
        for fork in &self.forks {
            if let Err(e) = media.remove_fork(&self.media_session, fork.fork).await {
                warn!(server = %self.server, error = %e, "A recording fork was not removed");
            }
        }
    }
}

impl SiprecError {
    /// Whether the server looks down (it did not answer, could not be
    /// reached, or said it is unavailable), rather than refusing this call.
    pub fn server_down(&self) -> bool {
        match self {
            SiprecError::Send(_) | SiprecError::Timeout => true,
            SiprecError::Refused(code) => *code >= 500,
            SiprecError::Media(_) | SiprecError::Answer(_) => false,
        }
    }
}

fn send(e: impl std::fmt::Display) -> SiprecError {
    SiprecError::Send(e.to_string())
}

/// The offer: one `sendonly` section per fork, labelled, in its leg's codec.
pub fn offer_sdp(ip: IpAddr, forks: &[ForkedLeg]) -> String {
    let family = if ip.is_ipv6() { "IP6" } else { "IP4" };
    let session: u32 = rand::random();
    let mut sdp = format!(
        "v=0\r\no=FCP {session} 1 IN {family} {ip}\r\ns=SIPREC\r\nc=IN {family} {ip}\r\nt=0 0\r\n"
    );
    for (fork, label) in forks.iter().zip(LABELS) {
        let events = fork.telephone_event != fork.payload_type;
        let formats = if events {
            format!("{} {}", fork.payload_type, fork.telephone_event)
        } else {
            fork.payload_type.to_string()
        };
        sdp.push_str(&format!("m=audio {} RTP/AVP {formats}\r\n", fork.port));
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
        sdp.push_str(&format!("a=label:{label}\r\na=sendonly\r\n"));
    }
    sdp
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
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answered {
    label: Option<String>,
    to: Option<ForkDestination>,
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
                sections.push(Section {
                    port,
                    address: None,
                    label: None,
                    rtcp: None,
                    receives: session_receives,
                    audio: media == "audio",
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
                    })
                }
                Some(_) => None,
                None if s.port == 0 => None,
                None => return Err("an audio section with no address".into()),
            };
            Ok(Answered { label: s.label, to })
        })
        .collect()
}

/// Where stream `label` goes: the section with that label, or else the
/// section in its place (RFC 3264 §6: an answer's sections are the offer's,
/// in order).
fn pick(streams: &[Answered], label: &str, index: usize) -> Option<ForkDestination> {
    let by_label = streams.iter().find(|s| s.label.as_deref() == Some(label));
    by_label.or_else(|| streams.get(index)).and_then(|s| s.to)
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
        let sdp = offer_sdp(
            "192.0.2.10".parse().unwrap(),
            &[fork(MediaLeg::A, 40000, 0), fork(MediaLeg::B, 40002, 8)],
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
        assert_eq!(pick(&streams, "1", 0), None);
        assert_eq!(pick(&streams, "2", 1), None);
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
