//! Conference call handler trait for routing SIP INVITEs to conference rooms.
//!
//! This trait is implemented by `fcp-conference-server`'s `ConferenceCallHandler`
//! and plugged into `SipMessageHandler` to intercept INVITEs destined for
//! conference room numbers before the normal B2BUA / flow routing takes over.

use anyhow::Result;
use std::net::SocketAddr;

/// Trait for handling conference-bound SIP calls.
///
/// Implementors check whether an incoming INVITE targets a conference room
/// and, if so, handle the full lifecycle (answer, PIN collection, mixer join).
#[async_trait::async_trait]
pub trait ConferenceHandler: Send + Sync {
    /// Returns `true` if this request should be handled as a conference call
    /// (i.e., the Request-URI user part matches a known meeting room number
    /// in the caller's tenant). `peer` is where the request came from: a
    /// trusted edge names the caller's tenant.
    async fn can_handle(&self, request: &sip_core::Request, peer: SocketAddr) -> bool;

    /// Handle an INVITE for a conference room.
    ///
    /// The implementor is responsible for:
    /// - Looking up the meeting configuration
    /// - Sending provisional/final SIP responses via `handle`
    /// - Setting up RTP and the audio bridge
    /// - PIN authentication (if required)
    ///
    /// `peer_identity` is the verified TLS client certificate of the
    /// connection the INVITE arrived on (mutual TLS), `None` otherwise.
    /// An inter-node conference trunk is authorized by it and by
    /// nothing in the message.
    async fn handle_invite(
        &self,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
        peer: SocketAddr,
        peer_identity: Option<std::sync::Arc<sip_transport::PeerIdentity>>,
    ) -> Result<()>;

    /// Wait, briefly, while `request`'s call is still joining the room:
    /// answered, its participant listed, its session not stored yet. The
    /// node calls it before taking any request in a dialog but ACK and
    /// BYE, so a hold or an INFO sent just after the answer finds the
    /// call rather than being refused 481. Returns at once for a call
    /// that is not joining.
    async fn settle(&self, _request: &sip_core::Request) {}

    /// Whether `request` is in one of the room's dialogs: a participant's
    /// re-INVITE. The room keeps its participants' dialogs itself, not in
    /// the node's dialog manager, so an INVITE in one would otherwise be
    /// taken for a request in no dialog and refused 481.
    fn holds_dialog(&self, _request: &sip_core::Request) -> bool {
        false
    }

    /// A 2xx this node sent was never ACKed (RFC 3261 §13.3.1.4). When it
    /// opened one of the room's dialogs, the participant's call is ended
    /// with a BYE and `true` returned; `false` leaves it to the node.
    async fn answer_not_acknowledged(
        &self,
        _success: &sip_transaction::UnacknowledgedSuccess,
    ) -> bool {
        false
    }

    /// Handle a mid-dialog re-INVITE for a conference participant.
    ///
    /// Processes codec changes, hold/resume, and IP address updates.
    /// Returns a SIP response (200 OK with SDP answer on success).
    /// Returns `Err` if the call_id is unknown (not a conference call),
    /// so the caller can fall through to normal B2BUA re-INVITE handling.
    ///
    /// Async because a participant adding video mid-call needs a second
    /// port pair and socket.
    async fn handle_reinvite(&self, request: &sip_core::Request) -> Result<sip_core::Response>;

    /// Clean up when a BYE is received for a conference participant.
    ///
    /// Called with the SIP Call-ID so the handler can remove the participant
    /// from the mixer and abort the audio bridge task.
    ///
    /// This is intentionally **not** async because `SipMessageHandler::handle_bye`
    /// is synchronous. Implementations should perform only cheap, non-blocking
    /// cleanup (e.g. remove from DashMap, abort a JoinHandle).
    ///
    /// Returns `Ok(())` if this call_id belonged to a conference session and was
    /// cleaned up. Returns `Err` if the call_id is unknown (not a conference call),
    /// so the caller can fall through to normal B2BUA BYE handling.
    fn handle_bye(&self, call_id: &str) -> Result<()>;

    /// Clean up when a CANCEL is received for a conference INVITE.
    ///
    /// Called with the SIP Call-ID. Removes any in-progress session that
    /// was being set up (port allocation, PIN collection, audio bridge).
    /// Returns `Ok(true)` if this call_id was a conference session and was cancelled.
    /// Returns `Ok(false)` if unknown (not a conference call).
    fn handle_cancel(&self, call_id: &str) -> Result<bool>;

    /// Handle a mid-dialog UPDATE for a conference participant (RFC 3311).
    ///
    /// Processes session parameter changes (hold/resume, address updates).
    /// Returns `Ok(Response)` on success, `Err` if call_id is unknown.
    fn handle_update(&self, request: &sip_core::Request) -> Result<sip_core::Response>;

    /// Handle a SIP INFO request for a conference participant.
    ///
    /// Parses DTMF digits from `application/dtmf-relay` body and routes them
    /// to the conference DTMF handler. Returns `Ok(Response)` (200 OK) on
    /// success, `Err` if call_id is unknown.
    fn handle_info(&self, request: &sip_core::Request) -> Result<sip_core::Response>;

    /// Handle a SIP SUBSCRIBE for the conference event package (RFC 4575).
    ///
    /// Processes subscriptions to `Event: conference` for a specific room.
    /// Returns `Ok(Response)` (200 OK) if the request targets a conference room,
    /// `Err` if the request is not for a conference (falls through to B2BUA).
    async fn handle_subscribe(
        &self,
        request: &sip_core::Request,
        handle: &sip_transaction::ServerTransactionHandle,
    ) -> Result<()>;

    /// Handle a SIP REFER targeting a conference room.
    ///
    /// Accepts a REFER with Refer-To pointing to a conference room number.
    /// The handler should set up the referred party as a new conference participant.
    /// Returns `Ok(Response)` if handled, `Err` if not a conference REFER.
    fn handle_refer(&self, request: &sip_core::Request) -> Result<sip_core::Response>;

    /// Handle an in-dialog NOTIFY for a conference participant: the
    /// outcome of a REFER this handler sent (RFC 3515 §2.4.5), as a
    /// migrating caller's leg reports it (`docs/DISTRIBUTED_CONFERENCING.md`,
    /// phase 5).
    /// Returns `Ok(Response)` if the Call-ID belongs to a session this
    /// handler holds, `Err` otherwise, so the caller can fall through to
    /// normal B2BUA NOTIFY handling.
    fn handle_notify(&self, _request: &sip_core::Request) -> Result<sip_core::Response> {
        Err(anyhow::anyhow!("not a conference NOTIFY"))
    }
}
