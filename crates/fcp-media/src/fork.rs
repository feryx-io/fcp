//! A call's legs forked to a recording server (`docs/SIPREC.md` §4.1).
//!
//! Each leg's packets go to the server as they arrived at the node,
//! decrypted and before any transcoding, under a stream of the fork's own
//! (forge-engine's `MediaSession::add_fork`). So each stream's SDP names
//! the codec its leg sends, and a recording server hears every party in
//! the codec they spoke, without the node decoding anything.

use crate::backend::MediaLeg;
use std::net::SocketAddr;

/// One leg's fork, ports bound, not yet sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkedLeg {
    /// forge-engine's id for the fork.
    pub fork: u64,
    /// A, the caller's side, or B, the callee's.
    pub leg: MediaLeg,
    /// The fork's RTP port, for the offer.
    pub port: u16,
    /// What the leg sends, and so what the fork sends.
    pub payload_type: u8,
    /// The `a=rtpmap` encoding, e.g. `PCMU/8000` or `opus/48000/2`.
    pub rtpmap: String,
    pub clock_rate: u32,
    /// The leg's telephone-event payload type.
    pub telephone_event: u8,
}

/// Where a fork sends, from the server's answer.
#[derive(Debug, Clone)]
pub struct ForkDestination {
    pub rtp: SocketAddr,
    pub rtcp: Option<SocketAddr>,
    /// The fork's own SRTP key (the one its `a=crypto` offered), when it
    /// sends SRTP (`docs/SIPREC.md` §2.2).
    pub srtp: Option<forge_rtp::srtp::SrtpKeyMaterial>,
}

/// What a leg sends now: a transfer can change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegCodec {
    pub leg: MediaLeg,
    pub payload_type: u8,
    pub rtpmap: String,
    pub clock_rate: u32,
    pub telephone_event: u8,
}

impl ForkedLeg {
    /// Take what the leg sends now.
    pub fn take_codec(&mut self, codec: &LegCodec) {
        self.payload_type = codec.payload_type;
        self.rtpmap = codec.rtpmap.clone();
        self.clock_rate = codec.clock_rate;
        self.telephone_event = codec.telephone_event;
    }
}

/// What a fork has sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForkCounters {
    pub packets_sent: u64,
    pub octets_sent: u64,
    pub packets_dropped: u64,
}

/// The `a=rtpmap` encoding of an audio codec at its RTP clock rate.
pub fn rtpmap(codec: forge_core::AudioCodec, clock_rate: u32) -> String {
    use forge_core::AudioCodec::*;
    match codec {
        PCMU => "PCMU/8000".into(),
        PCMA => "PCMA/8000".into(),
        // G.722's RTP clock is 8000 whatever it samples at (RFC 3551 §4.5.2).
        G722 => "G722/8000".into(),
        G729 => "G729/8000".into(),
        Opus => "opus/48000/2".into(),
        Speex => format!("speex/{clock_rate}"),
        ILBC => "iLBC/8000".into(),
        AMR => "AMR/8000".into(),
        AMRWB => "AMR-WB/16000".into(),
        PCM => format!("L16/{clock_rate}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtpmaps_name_the_rtp_clock() {
        assert_eq!(rtpmap(forge_core::AudioCodec::PCMU, 8000), "PCMU/8000");
        assert_eq!(rtpmap(forge_core::AudioCodec::G722, 16000), "G722/8000");
        assert_eq!(rtpmap(forge_core::AudioCodec::Opus, 48000), "opus/48000/2");
        assert_eq!(rtpmap(forge_core::AudioCodec::PCM, 16000), "L16/16000");
    }
}
