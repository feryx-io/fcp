# SIPREC: calls recorded to a recording server

Designed 2026-12-29. The questions (§7) were agreed the same day on
every recommendation; there is no real SRS to test against (Q9). S0–S5
are built (§9): forge-media v2026.12.29, then FCP v0.25.903–913, proved
against the stand-in SRS.

SIPREC (RFC 7866, with RFC 7865 metadata) is how a session border
controller or a PBX hands a call's media to a recording server (an SRS:
NICE, Verint, Oracle, Dubber, a carrier's compliance recorder) as it
happens. FCP has its configuration and some of its signalling, and records
nothing with it. This document says what is there, what is missing, and
the work, split between forge-media and FCP.

**The short answer to "forge-media, FCP, or both": both.** forge-media
gains a media fork in forge-engine and RFC 7865 metadata that a real SRS
accepts. FCP does the rest: the SIPREC session over siphon-rs, which calls
are recorded and where, consent, failure, encryption, the API and UI, and
the tests.

## 1. What exists

### 1.1 In FCP

- **The SBC is the only SIPREC client**, in `crates/fcp-sbc/src/siprec.rs`
  (`SiprecRecorder`). The call manager has none.
- **When it records:** each SBC's `[core.siprec] policy` (`none`, `all`,
  `selective`). Selective rules match the caller and callee by regex, the
  trunk and the direction.
- **Where it records:** the platform's recording servers, by priority, kept
  with the rules in the `siprec` table since C9d3
  (`fcp_core::siprec`). They are edited at `/api/v1/system/siprec/{servers,rules}`
  and on the admin UI's SIPREC page.
- **What it sends:** on the call's `Answered` event, an INVITE to the
  chosen server with a `multipart/mixed` body of an SDP and metadata XML,
  and a BYE at hangup (`fcp_sip::uac::send_siprec_invite`).
- **Local capture** under the same policy writes the call to a file on the
  SBC through `MediaManager::start_recording`, with rows in a
  `RecordingStore`. That part works.

### 1.2 Why nothing is recorded

1. **No media is offered.** `build_recording_sdp` offers both streams as
   `c=IN IP4 0.0.0.0` and `m=audio 0`. Port 0 turns a stream off (RFC 3264
   §5.1), so the SRS is told there is nothing to receive.
2. **No media is sent.** The server's answer is never read, and nothing
   forks a leg's RTP to it. There is no fork anywhere in the SBC or
   fcp-media.
3. **Not a SIPREC INVITE.** It carries neither `Require: siprec` nor
   `+sip.src` on the Contact (RFC 7866 §6.1.1), which is how an SRS tells
   a recording session from a call.
4. **Not RFC 7865 metadata.** `generate_metadata_xml` names the caller and
   callee and nothing else: no `urn:ietf:params:xml:ns:recording:1`
   namespace and no stream associations, so an SRS cannot tell which
   stream is whose.
5. **Not every call.** Only calls through the SBC; a call between two
   phones on a call manager never meets it. A call the SBC does not anchor
   could not be forked even if the fork existed.
6. **No tests** of any of it beyond the configuration being stored
   (`fcp-sbc/tests/settings.rs`).

### 1.3 In forge-media

- **`forge-siprec`** (0.2.2) has a client and a server side, metadata,
  forking and SRTP key handling, used by forge-api's own server.
  - **Its SIP is its own:** `sip.rs` builds requests by hand with its own
    dialog manager. FCP's SIP is siphon-rs, and two SIP stacks for one
    session is not an option.
  - **Its forker** (`forking.rs`) sends the bytes it is given from a new
    UDP socket: the leg's packets as they arrived, so SRTP stays under the
    caller's keys, and the SSRC and sequence space are the caller's.
  - **Its metadata** (`metadata.rs`) serializes `RecordingSession` with
    serde: `<recording><session>…</session><participant>…` without the
    namespace, ids or the `participantstreamassoc` and
    `sessionrecordingassoc` elements RFC 7865 §6 requires. Its parsing side
    is hardened (size cap, no DTDs) and worth keeping.
- **forge-engine's forwarding loop** (`forwarding.rs`) already decrypts
  and decodes each leg of an anchored call and feeds the recorder, a
  supervisor (`party.rs`) and the media bridge from that point. There is
  no packet-level tap: nothing can see a leg's decrypted RTP and send it
  somewhere else.

## 2. The model

**A SIPREC session is one more recording sink on an anchored call**, run
by whichever node anchors it: a call manager or the SBC, both through
fcp-sip and fcp-media.

- **One decision to record.** The call manager's `CallRecorder` (consent,
  the `call_recordings` row, the sources API, flow, queue, user, number,
  on demand) decides whether a call is recorded, as today. The SBC's
  `[core.siprec] policy` and rules decide for calls through the SBC. Each
  start names its **destinations**: a local file, SIPREC, or both.
- **The session.** The node is the SRC. It sends the SRS an INVITE from
  its own address over siphon-rs:
  - `Require: siprec`, a Contact with `+sip.src`, a `multipart/mixed`
    body;
  - an SDP with two `sendonly` audio sections, `a=label:1` (the caller's
    side) and `a=label:2` (the callee's), at ports the node bound for the
    session;
  - RFC 7865 metadata: the session, the two participants with their AORs
    and names, the two streams, and which participant sends which stream.
  - The SRS's answer names where each stream goes. The fork starts there.
- **The fork.** For each leg, forge-engine sends the SRS a copy of that
  leg's RTP **as it arrived, decrypted, before any transcoding**: the same
  codec and timing, under an SSRC and sequence numbers of the fork's own,
  protected with the session's own SRTP keys when it is encrypted
  (§2.2). No decoding and no re-encoding: the cost is a copy and a send.
- **Through the call.** Hold, resume and music on hold are re-INVITEs to
  the SRS with the streams' new directions, so the recorder does not take
  silence for media loss. Transfers keep the session and update its
  metadata (a participant leaves, another joins). The node's BYE at
  hangup, or the SRS's, ends it.
- **Failure.** An SRS that refuses or does not answer is replaced by the
  next by priority. A call whose recording is **required** (§7, Q5) ends
  if no SRS takes it; otherwise it goes on and the failure is an event.

### 2.1 Which calls

- **Anchoring.** A call to be recorded to SIPREC is anchored, as one that
  is recorded is today (the media decision already anchors for
  recording). Unanchored calls have no media at the node to fork.
- **Conference rooms and video** are not in this design (§6).

### 2.2 Encryption

- To an SRS reached over TLS (`sips:` or `;transport=tls`), the fork is
  SRTP with SDES keys the node makes for the session, as for a trunk.
- Over UDP or TCP the fork is plain RTP: keys are never named in the
  clear (`docs/NAT_AND_TLS.md` T2b's rule, applied to our own offers).
- A server can say `srtp = required`, refusing to record rather than
  send plain.

### 2.3 Where servers come from

- The platform's servers and rules, as today.
- A **tenant's own** servers (§7, Q4): a customer with their own recorder
  points FCP at it. Kept by tenant, with any digest credentials sealed at
  rest.

## 3. forge-media

1. **The fork, in forge-engine.**
   - `MediaSession::fork(side, dest, srtp: Option<SrtpOut>) -> ForkHandle`
     sends each packet the forwarding loop takes from `side`, after SRTP
     decryption and before transcoding.
   - Its own SSRC, sequence and timestamp base per fork, so a leg's socket
     swap (`swap_leg_sockets`), a re-INVITE or a transfer never shows as a
     jump; RTCP sender reports for it.
   - `ForkHandle::pause`/`resume`/`retarget`/`stop`; counters of packets
     and bytes.
   - A fork that cannot send (ICMP unreachable, a full buffer) never slows
     the call.
2. **RFC 7865 metadata in forge-siprec**, written to the schema:
   `<recording xmlns="urn:ietf:params:xml:ns:recording:1">` with `datamode`,
   `group`, `session`, `participant`, `stream`, `sessionrecordingassoc`
   and `participantstreamassoc`, ids as RFC 7865 §6 says. Partial updates
   for re-INVITEs (§6.2) and `stop-time` at the end. The parser keeps its
   hardening.
3. **forge-siprec's own SIP and forker** are left to forge-api: FCP uses
   neither (§7, Q10).

These land as forge-media releases first (a tag, then FCP's submodule
bump).

## 4. FCP

1. **`fcp_media`:** `MediaManager::fork_siprec(call, legs) -> SiprecFork`
   over forge-engine's fork, ports bound per session from the node's RTP
   range, and SDES keys made per stream.
2. **`fcp_sip::siprec`:** the SRC, shared by the call manager and the SBC.
   - The INVITE (§2) over siphon-rs, the answer read, the fork started on
     the answered addresses.
   - Re-INVITEs for hold, resume and transfer with partial metadata.
   - BYE at the end; the SRS's BYE taken.
   - Failover by priority, and `required` (§7, Q5).
   - `OPTIONS` to each server once a minute, so a server known to be down
     is not tried first.
3. **The call manager.** `CallRecorder::start` gains destinations; the
   recording sources (a user's `record_all_calls`, a number's
   `recording_enabled`, a flow, the API, on demand) can name SIPREC. Consent
   runs first, as for any recording.
4. **The SBC.** `SiprecRecorder` is replaced by `fcp_sip::siprec`; its
   policy and rules stay. Local capture is unchanged.
5. **Storage and API.**
   - Tenant servers beside the platform's (a `tenant_id` on `siprec`,
     credentials sealed).
   - A recording's row says where it went: `destinations`, and each SIPREC
     session's server, SRS session id, start, end and outcome.
   - Events: `recording.siprec_started`, `recording.siprec_failed`,
     `recording.siprec_ended`. Metrics: sessions up, failures, fork packets.
   - The admin UI's SIPREC page gains each server's state (from the
     OPTIONS), recent sessions, and a test call.
6. **Settings.** `[core.siprec]` keeps the SBC's policy. New keys follow
   the catalog's rules (`docs/SETTINGS.md`).

## 5. Tests

- **`fcp_testkit::siprec::StandInSrs`:** answers a SIPREC INVITE, checks
  `Require: siprec`, `+sip.src` and the metadata against RFC 7865's
  schema, receives both streams (plain or SRTP), and says what each
  carried. Re-INVITEs and BYE recorded.
- **Against the binaries:** a call through a call manager recorded to the
  stand-in, both parties' tones arriving on their own labelled streams;
  hold and resume; a blind transfer updating the metadata; an SRS down
  failing over; `required` ending the call; SRTP over TLS; a call through
  the SBC under `policy = all` and under a selective rule.
- **By hand:** one real SRS, if the owner has access to one (§7, Q9).

## 6. What this does not do

- **Receive SIPREC** (FCP as an SRS, recording another vendor's SBC).
  forge-siprec has an SRS side; it is a separate piece of work (§7, Q7).
- **Rooms and video.** A conference is a mix, not two legs; RFC 7866
  records it as one stream per participant or as the mix. Later, if asked
  for.
- **Recording calls FCP does not anchor.**
- **A test recording.** The admin's test of a server (§9, S4c) sends it
  OPTIONS from a call manager: it says whether the server answers, not
  whether it records. A test recording would need media with no call
  behind it to fork.

## 7. Questions

Each with a recommendation; all agreed on it 2026-12-29.

- **Q1. Where SIPREC runs.** Every node that anchors the call (call
  manager and SBC) through one `fcp_sip::siprec`, or the SBC only.
  *Recommended: every node.* A call between two phones never meets the
  SBC.
- **Q2. What is forked.** Each leg's packets as they arrived (no codec
  work), or decoded and re-encoded to one codec. *Recommended: packets as
  they arrived.* An SRS takes what the SDP names, and the cost stays a
  copy.
- **Q3. Consent.** SIPREC recordings go through the tenant's consent
  announcement like any other. *Recommended: yes.* The law that asks for
  consent does not care where the recording is kept.
- **Q4. Tenant servers.** Tenants may add their own recording servers.
  *Recommended: yes,* beside the platform's, which every tenant's calls
  can use only when the platform says so.
- **Q5. A recorder that is down.** The call goes on (fail open) or ends
  (fail closed). *Recommended: fail open by default, `required` per
  server for a regulated tenant.*
- **Q6. Encryption.** SRTP only over TLS, plain otherwise, with
  `srtp = required` to refuse plain. *Recommended: as stated.*
- **Q7. FCP as an SRS.** *Recommended: not now.*
- **Q8. Video and rooms.** *Recommended: not now* (§6).
- **Q9. A real SRS to test against by hand.** None (agreed 2026-12-29):
  the stand-in and the RFC's schema are the proof.
- **Q10. forge-siprec's SIP and forker.** FCP uses neither. *Recommended:*
  leave them to forge-api, and say so in the crate's docs.

## 8. Phases

- **S0 (forge-media):** forge-engine's fork (§3.1) and RFC 7865 metadata
  (§3.2), released.
- **S1 (FCP):** `fcp_media::fork_siprec`, `fcp_sip::siprec` and the
  stand-in SRS; the call manager recording a call to a platform server,
  from the API.
- **S2 (FCP):** every recording source naming SIPREC, consent, hold,
  resume and transfer, failover and `required`, SRTP.
- **S3 (FCP):** the SBC on `fcp_sip::siprec`, its policy and rules
  driving it; its old `SiprecRecorder` removed.
- **S4 (FCP):** tenant servers, the recording rows' destinations, events,
  metrics, the admin UI.
- **S5 (FCP):** a site's SIPREC sessions shipped up its link, so the
  cloud's sessions list has them (found missing by S4b).

## 9. What was built

| Phase | Where | What |
|---|---|---|
| S0 | forge-media #257, v2026.12.29 (forge-engine 0.9.0, forge-siprec 0.3.0) | forge-engine's fork (`MediaSession::add_fork`/`connect_fork`, fed after SRTP and before transcoding, its own SSRC, sequence and timestamps per run), RFC 7865 metadata with partial updates (`rfc7865.rs`) |
| S1 | FCP #677, v0.25.903–904; siphon-rs v2026.12.29.2 | `fcp_media` forks per leg with SDES keys, `fcp_sip::siprec::SiprecSession` (the INVITE with `Require: siprec`, `+sip.src`, two `sendonly` labelled streams and the metadata; BYE both ways), `fcp_testkit::siprec::StandInSrs`, the API's `destinations` |
| S2a | FCP #678, v0.25.905 | destinations per tenant (`compliance_policies.recording_destinations`, migration 207) and per source, failover by priority, `required`, the server's BYE handed to the next server, OPTIONS once a minute with servers known down tried last |
| S2b | FCP #679, v0.25.906 | hold and resume as re-INVITEs (`inactive`, the forks paused), transfers as partial metadata, SRTP over TLS, `srtp = required` |
| S3 | FCP #680, v0.25.907 | the SBC's `SiprecRecorder` (policy and rules) handing its picked calls to the shared `CallRecorder` with the SBC's server list; the old port-0 INVITE removed |
| S4a | FCP #681, v0.25.908–909 | a tenant's own servers (`/api/v1/siprec/servers`, migration 208), a platform server `offered` to tenants, a digest account per server (password sealed, never returned); a tenant's servers first, then the offered ones |
| S4b | FCP #682, v0.25.910 | `siprec_sessions` (migration 209: a row per server tried, outcome, reason, packets) and `call_recordings.destinations`; `recording.siprec_started`/`_failed`/`_ended` (SNMP `fcpSiprecFailed`); `fcp_siprec_*` metrics on the call manager and SBC; `/siprec/sessions` and `/system/siprec/sessions` |
| S4c | FCP #683, v0.25.911 | each node's probes kept (migration 210) and shown per server, a test by OPTIONS through a call manager, the SIPREC page's state, Test, `offered`, account and recent sessions, and a tenant's own page at `/admin/recording-servers` |
| S5 | FCP #684, v0.25.913 | `siprec_sessions` shipped up a site's link (migration 211: `ship_seq` and `site_id`), the cloud keeping each row under its site, `site_id` on the API and the SIPREC page |
