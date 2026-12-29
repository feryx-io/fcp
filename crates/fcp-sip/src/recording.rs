//! Starting and stopping a call's recording (`docs/COMPLIANCE_FOLLOWUPS.md`
//! §8.1).
//!
//! [`CallRecorder::start`] is the only way the call manager starts
//! recording a B2BUA call, whoever asks: the REST route, a flow's
//! `StartRecording` node, or the automatic sources (a user's
//! `record_all_calls`, a number's `recording_enabled`, the node's
//! `enable_recording`). Every start goes through the same steps:
//!
//! 1. the call's media session, from `media_session_id` — a call that is not
//!    anchored cannot be recorded;
//! 2. the tenant's consent plan: the prompt (or synthesised speech) played
//!    to both parties and **awaited**, so the first sample is written after
//!    the announcement ends;
//! 3. a failed announcement under `recording_consent_on_failure = skip`
//!    records nothing: the outcome is `refused`;
//! 4. the recorder, its `call_recordings` row, the call's `recording_path`
//!    and `recording_consent` (which its record carries), the notice tone
//!    when the policy asks for one, and a `recording.started` event.
//!
//! A call is recorded once: a second start while one runs is refused, so a
//! call recorded for several reasons has one recording. The recording stops
//! when the call ends ([`CallRecorder::call_ended`]).
//!
//! A start names its [`Destinations`]: the node's file (the default), a
//! SIPREC recording server (`docs/SIPREC.md`), or both. Consent runs first
//! whichever. SIPREC goes to the platform's enabled server of the lowest
//! priority; a recording to SIPREC alone has no `call_recordings` row yet.

use dashmap::mapref::entry::Entry;
use dashmap::DashMap;
use fcp_b2bua_core::{CallId, CallManager, LegSide};
use fcp_core::compliance::{
    ConsentPlan, RecordingCounters, NOTICE_TONE_HZ, NOTICE_TONE_MS, RECORDING_CONSENT_TEXT,
};
use fcp_core::recording::{CallRecording, CallRecordingSource};
use fcp_core::{RecordingConsent, RecordingId, UserId};
use fcp_events::{PlatformEvent, RecordingEvent};
use fcp_media::{AudioTarget, MediaManager};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

/// The longest a consent announcement may take before it counts as failed.
const ANNOUNCEMENT_LIMIT: Duration = Duration::from_secs(120);

/// How long synthesising the fallback sentence may take.
const SYNTHESIS_LIMIT: Duration = Duration::from_secs(10);

/// Why a recording did not start or stop.
#[derive(Debug, thiserror::Error)]
pub enum RecordingError {
    #[error("call not found")]
    CallNotFound,
    #[error("the call has ended")]
    CallEnded,
    #[error("the call's media is not anchored, so it cannot be recorded")]
    NotAnchored,
    #[error("this node has no media manager")]
    NoMedia,
    #[error("the call is already being recorded")]
    AlreadyRecording,
    #[error("the call is not being recorded")]
    NotRecording,
    #[error("the call's recording was not started on demand by this user")]
    NotStartedByUser,
    #[error(
        "the recording announcement could not be played and the tenant's policy does not \
         record without one"
    )]
    ConsentRefused,
    #[error("path must be a relative path without '..'")]
    InvalidPath,
    #[error("the media session could not record: {0}")]
    Media(String),
    #[error("recording not registered, so not kept: {0}")]
    NotRegistered(String),
    #[error("no SIPREC recording server is configured")]
    NoRecordingServer,
    #[error("the SIPREC recording server did not take the call: {0}")]
    Siprec(String),
    #[error("a recording goes somewhere: name a file, SIPREC or both")]
    NoDestination,
}

/// Where a recording goes (`docs/SIPREC.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Destinations {
    /// The node's own file, with its `call_recordings` row.
    pub file: bool,
    /// A SIPREC recording server.
    pub siprec: bool,
}

impl Default for Destinations {
    fn default() -> Self {
        Self::FILE
    }
}

impl Destinations {
    pub const FILE: Self = Self {
        file: true,
        siprec: false,
    };

    /// Destinations by name: `file`, `siprec`.
    pub fn parse(names: &[String]) -> Result<Self, String> {
        let mut out = Self {
            file: false,
            siprec: false,
        };
        for name in names {
            match name.as_str() {
                "file" => out.file = true,
                "siprec" => out.siprec = true,
                other => return Err(format!("no recording destination {other:?}")),
            }
        }
        Ok(out)
    }
}

/// A SIPREC session a start brought up, or why it did not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiprecOutcome {
    Recording {
        server: String,
        sip_call_id: String,
    },
    /// The file goes on; SIPREC did not take the call.
    Failed {
        reason: String,
    },
}

/// What the recorder needs to send SIPREC: the node's own SIP client and
/// the address its media is offered at.
struct SiprecClient {
    uac: Arc<crate::uac::SipUserAgentClient>,
    media_ip: fcp_core::live::Slot<String>,
}

/// A recording that has started.
#[derive(Debug, Clone, PartialEq)]
pub struct StartedRecording {
    /// The file's row, when the recording goes to a file.
    pub recording_id: Option<RecordingId>,
    /// The file, as its row and the call's record name it.
    pub file: Option<String>,
    pub consent: RecordingConsent,
    /// The SIPREC session, when one was asked for.
    pub siprec: Option<SiprecOutcome>,
}

/// Where a new recording is written.
#[derive(Debug, Clone)]
pub enum RecordingPath {
    /// `<tenant>/<yyyy>/<mm>/<dd>/<call-id>.<extension>` under the node's
    /// recording directory.
    Dated { extension: &'static str },
    /// A path the API's caller supplied, placed under the tenant's
    /// directory.
    Supplied(String),
}

impl RecordingPath {
    /// The default: a WAV file named for the call.
    pub fn wav() -> Self {
        RecordingPath::Dated { extension: "wav" }
    }
}

/// A recording the recorder holds for a call. `recording` is `None` while
/// its start is still in its consent step.
struct Active {
    /// Past its consent step and recording somewhere.
    started: bool,
    /// The file's row, when it records to a file.
    recording: Option<RecordingId>,
    /// The SIPREC session, when it records to one.
    siprec: Option<crate::siprec::SiprecSession>,
    source: CallRecordingSource,
    /// The party who asked, for an `on_demand` recording.
    started_by: Option<UserId>,
    session_id: fcp_core::CallId,
    notice: Option<JoinHandle<()>>,
}

/// Starts, stops and ends the recordings of a node's calls.
pub struct CallRecorder {
    call_manager: Arc<CallManager>,
    media_manager: Option<Arc<MediaManager>>,
    storage: Option<Arc<fcp_core::DynStorage>>,
    active: DashMap<CallId, Active>,
    siprec: std::sync::OnceLock<SiprecClient>,
}

impl CallRecorder {
    pub fn new(
        call_manager: Arc<CallManager>,
        media_manager: Option<Arc<MediaManager>>,
        storage: Option<Arc<fcp_core::DynStorage>>,
    ) -> Self {
        Self {
            call_manager,
            media_manager,
            storage,
            active: DashMap::new(),
            siprec: std::sync::OnceLock::new(),
        }
    }

    /// Let recordings go to SIPREC: the node's SIP client sends the
    /// INVITE, and `media_ip` is the address its media is offered at. The
    /// first call wins.
    pub fn enable_siprec(
        &self,
        uac: Arc<crate::uac::SipUserAgentClient>,
        media_ip: fcp_core::live::Slot<String>,
    ) {
        let _ = self.siprec.set(SiprecClient { uac, media_ip });
    }

    /// Be told when a call's parties change, so a party's own recording
    /// ends when they leave the call (`docs/DEEP_TESTING_2.md` D4: one
    /// started by a party who then transferred themselves out went on
    /// recording the two left, and no one on the call could stop it).
    pub fn install(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        self.call_manager
            .set_on_parties_changed(Arc::new(move |call_id, _users| {
                let Some(me) = me.upgrade() else { return };
                if !me.active.contains_key(&call_id) {
                    return;
                }
                tokio::spawn(async move { me.parties_changed(&call_id).await });
            }));
        let me = Arc::downgrade(self);
        self.call_manager
            .set_on_leg_replaced(Arc::new(move |call_id, side| {
                let Some(me) = me.upgrade() else { return };
                if !me.active.contains_key(&call_id) {
                    return;
                }
                tokio::spawn(async move { me.party_joined(&call_id, side).await });
            }));
    }

    /// Tell a party who joined a recorded call (a transfer's target, a
    /// retriever, a pickup) that it is recorded, as its first parties were
    /// told: the tenant's announcement, or one notice tone where the tenant
    /// only beeps (`docs/DEEP_TESTING_2.md` D4).
    async fn party_joined(&self, call_id: &CallId, side: LegSide) {
        let (session_id, tenant) = match (
            self.active.get(call_id),
            self.call_manager.get_call(call_id),
        ) {
            // Still in its consent step: the parties are being told now.
            (Some(active), Some(call)) if active.started => {
                // A room on the other side is told by the room, not here.
                if call.conference_room.is_some() || call.state.is_terminal() {
                    return;
                }
                (active.session_id, call.tenant_id)
            }
            _ => return,
        };
        let Some(media) = self.media_manager.clone() else {
            return;
        };
        let target = match side {
            LegSide::A => AudioTarget::ParticipantA,
            LegSide::B => AudioTarget::ParticipantB,
        };
        let plan = ConsentPlan::resolve(
            self.storage
                .as_ref()
                .and_then(|s| s.compliance_store())
                .map(|s| s.as_ref()),
            self.storage
                .as_ref()
                .and_then(|s| s.prompt_store())
                .map(|s| s.as_ref()),
            &tenant,
        )
        .await;
        if plan.announce {
            info!(call_id = %call_id, side = ?side, "A party joined a recorded call; telling them");
            announce(&media, &session_id, &plan, call_id, target).await;
        } else if plan.notice_interval.is_some() {
            if let Err(e) = media
                .play_tone(&session_id, NOTICE_TONE_HZ, NOTICE_TONE_MS, 0.25, target)
                .await
            {
                debug!(call_id = %call_id, error = %e, "Recording notice not played to a party who joined");
            }
        }
    }

    /// End the call's on-demand recording if the party who started it is
    /// no longer on the call.
    async fn parties_changed(&self, call_id: &CallId) {
        let starter = match self.active.get(call_id) {
            Some(active) if active.source == CallRecordingSource::OnDemand => active.started_by,
            _ => None,
        };
        let Some(starter) = starter else { return };
        let Some(call) = self.call_manager.get_call(call_id) else {
            return;
        };
        if call.state.is_terminal()
            || call.caller_user_id == Some(starter)
            || call.callee_user_id == Some(starter)
        {
            return;
        }
        info!(call_id = %call_id, user_id = %starter,
            "The party who started the recording left the call; it ends");
        match self.stop_on_demand(call_id, starter).await {
            Ok(()) | Err(RecordingError::NotRecording) => {}
            Err(e) => {
                warn!(call_id = %call_id, error = %e, "A departed party's recording was not stopped")
            }
        }
    }

    /// Whether a recording of `call_id` is running or starting.
    pub fn is_recording(&self, call_id: &CallId) -> bool {
        self.active.contains_key(call_id)
    }

    /// Record `call_id` for `source` to a file, after the tenant's consent
    /// step.
    pub async fn start(
        &self,
        call_id: &CallId,
        source: CallRecordingSource,
        path: RecordingPath,
    ) -> Result<StartedRecording, RecordingError> {
        self.start_as(call_id, source, path, None, Destinations::FILE)
            .await
    }

    /// [`Self::start`] to `destinations`.
    pub async fn start_to(
        &self,
        call_id: &CallId,
        source: CallRecordingSource,
        path: RecordingPath,
        destinations: Destinations,
    ) -> Result<StartedRecording, RecordingError> {
        self.start_as(call_id, source, path, None, destinations)
            .await
    }

    /// Record `call_id` because `user`, one of its parties, asked
    /// (`docs/RECORD_AND_CONTACTS.md` §2). The caller has checked that they
    /// may.
    pub async fn start_on_demand(
        &self,
        call_id: &CallId,
        user: UserId,
    ) -> Result<StartedRecording, RecordingError> {
        self.start_as(
            call_id,
            CallRecordingSource::OnDemand,
            RecordingPath::wav(),
            Some(user),
            Destinations::FILE,
        )
        .await
    }

    async fn start_as(
        &self,
        call_id: &CallId,
        source: CallRecordingSource,
        path: RecordingPath,
        started_by: Option<UserId>,
        destinations: Destinations,
    ) -> Result<StartedRecording, RecordingError> {
        if !destinations.file && !destinations.siprec {
            return Err(RecordingError::NoDestination);
        }
        let media = self.media_manager.clone().ok_or(RecordingError::NoMedia)?;
        // A server to record to, found before anyone is told: none, and a
        // start to SIPREC is refused at once.
        let siprec_server = if destinations.siprec {
            Some(self.siprec_server().await?)
        } else {
            None
        };
        let call = self
            .call_manager
            .get_call(call_id)
            .ok_or(RecordingError::CallNotFound)?;
        if call.state.is_terminal() {
            return Err(RecordingError::CallEnded);
        }
        let session_id = match (call.media_anchored, call.media_session_id) {
            (true, Some(session)) => session,
            _ => return Err(RecordingError::NotAnchored),
        };
        let tenant = call.tenant_id;

        // Claim the call before the first await: a second start while this
        // one announces is refused, and a start abandoned midway releases it.
        match self.active.entry(*call_id) {
            Entry::Occupied(_) => return Err(RecordingError::AlreadyRecording),
            Entry::Vacant(slot) => {
                slot.insert(Active {
                    started: false,
                    recording: None,
                    siprec: None,
                    source,
                    started_by,
                    session_id,
                    notice: None,
                });
            }
        }
        let mut claim = Claim {
            active: &self.active,
            call_id: *call_id,
            held: true,
        };

        let relative = match path {
            RecordingPath::Supplied(supplied) => {
                fcp_core::recording::tenant_recording_path(&tenant, &supplied)
                    .ok_or(RecordingError::InvalidPath)?
                    .to_string_lossy()
                    .into_owned()
            }
            RecordingPath::Dated { extension } => {
                dated_path(&media, &tenant, call_id, extension).await
            }
        };

        let plan = ConsentPlan::resolve(
            self.storage
                .as_ref()
                .and_then(|s| s.compliance_store())
                .map(|s| s.as_ref()),
            self.storage
                .as_ref()
                .and_then(|s| s.prompt_store())
                .map(|s| s.as_ref()),
            &tenant,
        )
        .await;
        let announced =
            plan.announce && announce(&media, &session_id, &plan, call_id, AudioTarget::Both).await;

        // The parties may have hung up while they were being told.
        if self
            .call_manager
            .get_call(call_id)
            .is_none_or(|c| c.state.is_terminal())
        {
            return Err(RecordingError::CallEnded);
        }
        let consent = plan.outcome(announced);
        RecordingCounters::global().note(source.as_str(), consent);
        let _ = self
            .call_manager
            .update_call(call_id, |c| c.recording_consent = Some(consent));
        let core_call_id = fcp_core::CallId::from_uuid(*call_id.as_uuid());

        if consent == RecordingConsent::Refused {
            warn!(
                call_id = %call_id,
                tenant_id = %tenant,
                source = source.as_str(),
                "Recording not started: the consent announcement failed and the policy says skip"
            );
            self.publish(PlatformEvent::Recording(RecordingEvent::Failed {
                recording_id: String::new(),
                call_id: core_call_id,
                tenant_id: tenant,
                source: source.as_str().to_string(),
                reason: "consent_refused".to_string(),
                timestamp: SystemTime::now(),
            }));
            return Err(RecordingError::ConsentRefused);
        }

        let recorded = if destinations.file {
            media
                .start_recording(&session_id, relative.clone())
                .await
                .map_err(|e| RecordingError::Media(e.to_string()))?;
            let file = media.recording_file(&relative);

            // A recording with no row cannot be found by retention, a hold or
            // an erasure: without one, it does not go ahead.
            let mut row =
                CallRecording::starting(tenant, core_call_id.to_string(), source, file.clone());
            row.consent = consent;
            row.node_id = self.call_manager.node_id().map(str::to_string);
            if let Some(store) = self.storage.as_ref().and_then(|s| s.call_recording_store()) {
                if let Err(e) = store.create_call_recording(&row).await {
                    let _ = media.stop_recording(&session_id).await;
                    let _ = tokio::fs::remove_file(&file).await;
                    return Err(RecordingError::NotRegistered(e.to_string()));
                }
            }
            let path = file.clone();
            let _ = self
                .call_manager
                .update_call(call_id, |c| c.recording_path = Some(path));
            Some((row, file))
        } else {
            None
        };

        let mut siprec_session = None;
        let siprec = match siprec_server {
            None => None,
            Some(server) => match self.start_siprec(&media, &call, &session_id, &server).await {
                Ok(session) => {
                    let outcome = SiprecOutcome::Recording {
                        server: session.server().to_string(),
                        sip_call_id: session.sip_call_id(),
                    };
                    siprec_session = Some(session);
                    Some(outcome)
                }
                Err(e) if recorded.is_some() => {
                    warn!(call_id = %call_id, server = %server, error = %e,
                        "SIPREC did not take the call; it is recorded to a file alone");
                    Some(SiprecOutcome::Failed {
                        reason: e.to_string(),
                    })
                }
                Err(e) => return Err(RecordingError::Siprec(e.to_string())),
            },
        };

        let notice = plan.notice_interval.map(|every| {
            spawn_notice(
                Arc::clone(&self.call_manager),
                Arc::clone(&media),
                *call_id,
                session_id,
                every,
            )
        });
        if let Some(mut active) = self.active.get_mut(call_id) {
            active.started = true;
            active.recording = recorded.as_ref().map(|(row, _)| row.id);
            active.siprec = siprec_session;
            active.notice = notice;
        }
        claim.held = false;

        // A call that ended while the recorder started found nothing to stop
        // then: stop it now.
        if self
            .call_manager
            .get_call(call_id)
            .is_none_or(|c| c.state.is_terminal())
        {
            let _ = self.stop(call_id).await;
            return Err(RecordingError::CallEnded);
        }

        info!(
            call_id = %call_id,
            tenant_id = %tenant,
            recording = ?recorded.as_ref().map(|(row, _)| row.id),
            source = source.as_str(),
            consent = consent.as_str(),
            path = ?recorded.as_ref().map(|(_, file)| file),
            siprec = ?siprec,
            "Call recording started"
        );
        if let Some((row, _)) = &recorded {
            self.publish(PlatformEvent::Recording(RecordingEvent::Started {
                recording_id: row.id.to_string(),
                call_id: core_call_id,
                tenant_id: tenant,
                source: source.as_str().to_string(),
                consent: consent.as_str().to_string(),
                started_by,
                timestamp: SystemTime::now(),
            }));
        }
        let (recording_id, file) = match recorded {
            Some((row, file)) => (Some(row.id), Some(file)),
            None => (None, None),
        };
        Ok(StartedRecording {
            recording_id,
            file,
            consent,
            siprec,
        })
    }

    /// The platform's enabled SIPREC server of the lowest priority.
    async fn siprec_server(&self) -> Result<String, RecordingError> {
        if self.siprec.get().is_none() {
            return Err(RecordingError::NoRecordingServer);
        }
        let storage = self
            .storage
            .as_ref()
            .ok_or(RecordingError::NoRecordingServer)?;
        let stored = fcp_core::storage::TrunkStore::list_siprec(storage.as_ref())
            .await
            .map_err(|e| RecordingError::Siprec(format!("the servers could not be read: {e}")))?;
        stored
            .into_iter()
            .filter_map(|s| match s.entry {
                fcp_core::siprec::SiprecEntry::Server(server) if server.enabled => Some(server),
                _ => None,
            })
            .min_by_key(|s| s.priority)
            .map(|s| s.uri)
            .ok_or(RecordingError::NoRecordingServer)
    }

    /// Bring up a SIPREC session for `call` with `server`.
    async fn start_siprec(
        &self,
        media: &Arc<MediaManager>,
        call: &fcp_b2bua_core::Call,
        session_id: &fcp_core::CallId,
        server: &str,
    ) -> Result<crate::siprec::SiprecSession, crate::siprec::SiprecError> {
        let client = self.siprec.get().expect("a server means SIPREC is on");
        let media_ip = client
            .media_ip
            .load()
            .parse()
            .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        // The callee by the address dialed (the caller's To), not the
        // contact the B leg reached.
        let dialed = call
            .original_invite
            .as_ref()
            .and_then(|invite| invite.headers().get("To"))
            .and_then(header_uri);
        let recorded = crate::siprec::Recorded {
            media_session: *session_id,
            caller: crate::siprec::Party {
                aor: Some(call.a_leg.remote_uri.clone()).filter(|u| !u.is_empty()),
                name: call.a_leg.remote_display_name.clone(),
            },
            callee: crate::siprec::Party {
                aor: dialed.or_else(|| call.b_leg.as_ref().map(|l| l.remote_uri.clone())),
                name: call
                    .b_leg
                    .as_ref()
                    .and_then(|l| l.remote_display_name.clone()),
            },
            media_ip,
        };
        crate::siprec::SiprecSession::start(&client.uac, media, server, &recorded).await
    }

    /// Stop the call's recording for `user`: only one they started on
    /// demand. Any other recording (the user's own record-all among them)
    /// goes on.
    pub async fn stop_on_demand(
        &self,
        call_id: &CallId,
        user: UserId,
    ) -> Result<(), RecordingError> {
        let theirs = match self.active.get(call_id) {
            None => return Err(RecordingError::NotRecording),
            Some(active) => {
                active.source == CallRecordingSource::OnDemand && active.started_by == Some(user)
            }
        };
        if !theirs {
            return Err(RecordingError::NotStartedByUser);
        }
        self.stop(call_id).await
    }

    /// Stop the call's recording and close its row.
    pub async fn stop(&self, call_id: &CallId) -> Result<(), RecordingError> {
        // A start still announcing is not a recording yet: leave it.
        let taken = self.active.remove_if(call_id, |_, active| active.started);
        let Some((_, active)) = taken else {
            return Err(RecordingError::NotRecording);
        };
        if let Some(notice) = &active.notice {
            notice.abort();
        }
        let media = self.media_manager.as_ref().ok_or(RecordingError::NoMedia)?;
        if let (Some(session), Some(client)) = (active.siprec, self.siprec.get()) {
            session.stop(&client.uac, media).await;
        }
        if active.recording.is_some() {
            if let Err(e) = media.stop_recording(&active.session_id).await {
                debug!(call_id = %call_id, error = %e, "The media session had no recording to stop");
            }
        }
        let ended_at = SystemTime::now();
        let Some(recording_id) = active.recording else {
            return Ok(());
        };
        let Some(store) = self.storage.as_ref().and_then(|s| s.call_recording_store()) else {
            return Ok(());
        };
        if let Err(e) = store.finish_call_recording(&recording_id, ended_at).await {
            warn!(call_id = %call_id, recording = %recording_id, error = %e, "Could not close the recording's row");
        }
        if let Ok(Some(row)) = store.get_call_recording(&recording_id).await {
            let size = tokio::fs::metadata(&row.path).await.map(|m| m.len()).ok();
            // Kept on the row, for the tenant's storage
            // (docs/STORAGE_MONITORING.md T3).
            if let (Some(size), Some(usage)) = (
                size,
                self.storage.as_ref().and_then(|s| s.storage_usage_store()),
            ) {
                if let Err(e) = usage
                    .set_file_size("call_recordings", &recording_id.to_string(), size)
                    .await
                {
                    debug!(recording = %recording_id, error = %e, "Could not keep the recording's size");
                }
            }
            let size_bytes = size.unwrap_or(0);
            let duration_ms = ended_at
                .duration_since(row.started_at)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            info!(call_id = %call_id, recording = %recording_id, duration_ms, size_bytes, "Call recording stopped");
            self.publish(PlatformEvent::Recording(RecordingEvent::Completed {
                recording_id: recording_id.to_string(),
                call_id: fcp_core::CallId::from_uuid(*call_id.as_uuid()),
                tenant_id: row.tenant_id,
                duration_ms,
                size_bytes,
                url: row.path,
                timestamp: ended_at,
            }));
        }
        Ok(())
    }

    /// The call is over: stop its recording, if it has one, before its media
    /// session goes. Quiet when there is nothing to stop.
    pub async fn call_ended(&self, call_id: &CallId) {
        if self.active.contains_key(call_id) {
            match self.stop(call_id).await {
                Ok(()) | Err(RecordingError::NotRecording) => {}
                Err(e) => {
                    warn!(call_id = %call_id, error = %e, "Recording not stopped at the end of the call")
                }
            }
        }
    }

    fn publish(&self, event: PlatformEvent) {
        if let Some(events) = self.call_manager.events() {
            let events = Arc::clone(events);
            tokio::spawn(async move {
                if let Err(e) = events.publish(event).await {
                    warn!(error = %e, "Failed to publish a recording event");
                }
            });
        }
    }
}

/// The URI of a `From`- or `To`-style header value: inside its angle
/// brackets, or before its parameters.
fn header_uri(value: &str) -> Option<String> {
    let uri = match (value.find('<'), value.find('>')) {
        (Some(open), Some(close)) if open < close => &value[open + 1..close],
        _ => value.split(';').next().unwrap_or(value),
    };
    let uri = uri.trim();
    (!uri.is_empty()).then(|| uri.to_string())
}

/// Releases a claimed call if its start does not finish.
struct Claim<'a> {
    active: &'a DashMap<CallId, Active>,
    call_id: CallId,
    held: bool,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        if self.held {
            self.active
                .remove_if(&self.call_id, |_, active| !active.started);
        }
    }
}

/// The dated path for a new recording of `call_id`: named for the call, and
/// for the call and a count when an earlier recording of it is there.
async fn dated_path(
    media: &MediaManager,
    tenant: &fcp_core::TenantId,
    call_id: &CallId,
    extension: &str,
) -> String {
    let dir = fcp_core::recording::dated_recording_dir(tenant, SystemTime::now());
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{call_id}.{extension}")
        } else {
            format!("{call_id}-{n}.{extension}")
        };
        let relative = dir.join(name).to_string_lossy().into_owned();
        let taken = tokio::fs::try_exists(media.recording_file(&relative))
            .await
            .unwrap_or(false);
        if !taken {
            return relative;
        }
        n += 1;
    }
}

/// Play the consent announcement to `target` and wait for it to end. True
/// when it was heard to the end.
async fn announce(
    media: &MediaManager,
    session_id: &fcp_core::CallId,
    plan: &ConsentPlan,
    call_id: &CallId,
    target: AudioTarget,
) -> bool {
    let audio = match &plan.prompt_audio {
        Some(path) => Some(path.to_string_lossy().into_owned()),
        None => match media.tts_service() {
            Some(tts) => {
                match tokio::time::timeout(
                    SYNTHESIS_LIMIT,
                    tts.synthesize(RECORDING_CONSENT_TEXT, None, None),
                )
                .await
                {
                    Ok(Ok(path)) => Some(path.to_string_lossy().into_owned()),
                    Ok(Err(e)) => {
                        warn!(call_id = %call_id, error = %e, "Recording-consent speech not synthesised");
                        None
                    }
                    Err(_) => {
                        warn!(call_id = %call_id, "Recording-consent speech timed out");
                        None
                    }
                }
            }
            None => None,
        },
    };
    let Some(audio) = audio else {
        warn!(call_id = %call_id, "The tenant asks for a recording announcement but there is no prompt audio and no TTS");
        return false;
    };
    let playback = match media.play_file(session_id, audio.clone(), target).await {
        Ok(id) => id,
        Err(e) => {
            warn!(call_id = %call_id, error = %e, "Recording announcement not played");
            return false;
        }
    };
    match tokio::time::timeout(
        ANNOUNCEMENT_LIMIT,
        media.wait_playback_completion(playback.clone()),
    )
    .await
    {
        Ok(Ok(())) => {
            info!(call_id = %call_id, audio = %audio, "Recording announcement played");
            true
        }
        Ok(Err(e)) => {
            warn!(call_id = %call_id, error = %e, "Recording announcement failed");
            false
        }
        Err(_) => {
            let _ = media.stop_playback(session_id, playback).await;
            warn!(call_id = %call_id, "Recording announcement did not finish in time");
            false
        }
    }
}

/// Beep to both parties every `every` while the call lasts.
fn spawn_notice(
    call_manager: Arc<CallManager>,
    media: Arc<MediaManager>,
    call_id: CallId,
    session_id: fcp_core::CallId,
    every: Duration,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tick.tick().await;
            if call_manager
                .get_call(&call_id)
                .is_none_or(|c| c.state.is_terminal())
            {
                return;
            }
            if let Err(e) = media
                .play_tone(
                    &session_id,
                    NOTICE_TONE_HZ,
                    NOTICE_TONE_MS,
                    0.25,
                    AudioTarget::Both,
                )
                .await
            {
                debug!(call_id = %call_id, error = %e, "Recording notice not played; stopping it");
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_s_uri_is_read_with_or_without_brackets() {
        assert_eq!(
            header_uri("\"Bob\" <sip:1002@e2e.local>;tag=x").as_deref(),
            Some("sip:1002@e2e.local")
        );
        assert_eq!(
            header_uri("sip:1002@e2e.local;tag=x").as_deref(),
            Some("sip:1002@e2e.local")
        );
        assert_eq!(header_uri(" "), None);
    }

    #[test]
    fn destinations_are_named() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            Destinations::parse(&names(&["siprec", "file"])),
            Ok(Destinations {
                file: true,
                siprec: true
            })
        );
        assert!(Destinations::parse(&names(&["tape"])).is_err());
        assert_eq!(Destinations::default(), Destinations::FILE);
    }
}
