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
use fcp_core::compliance::CompliancePolicy;
use fcp_core::compliance::{
    ConsentPlan, RecordingCounters, NOTICE_TONE_HZ, NOTICE_TONE_MS, RECORDING_CONSENT_TEXT,
};
use fcp_core::recording::{CallRecording, CallRecordingSource, RecordingDestination};
use fcp_core::siprec::{RecordingServer, SiprecSessionOutcome, SiprecSessionRecord};
use fcp_core::{RecordingConsent, RecordingId, UserId};
use fcp_events::{PlatformEvent, RecordingEvent};
use fcp_media::{AudioTarget, MediaLeg, MediaManager};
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
    #[error("the call's recording is required and no recording server took it: {0}")]
    Required(String),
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
        let list = names
            .iter()
            .map(|name| {
                RecordingDestination::parse(name)
                    .ok_or_else(|| format!("no recording destination {name:?}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::from_list(&list))
    }

    /// The destinations a list names.
    pub fn from_list(list: &[RecordingDestination]) -> Self {
        Self {
            file: list.contains(&RecordingDestination::File),
            siprec: list.contains(&RecordingDestination::Siprec),
        }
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
    /// Servers known to be down, by URI, since when: tried last until one
    /// answers again (an INVITE or the minute's OPTIONS).
    down: Arc<DashMap<String, std::time::Instant>>,
}

/// Ends a call whose required recording was lost (set by the SIP handler).
pub type RequiredLost = Arc<dyn Fn(CallId, String) + Send + Sync>;

/// How often each recording server is sent OPTIONS (`docs/SIPREC.md` §4.2).
const PROBE_EVERY: Duration = Duration::from_secs(60);

/// How long a probe waits for its answer.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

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
    siprec: Option<Arc<crate::siprec::SiprecSession>>,
    /// The session's `siprec_sessions` row.
    siprec_row: Option<SiprecRow>,
    /// The call ends if its SIPREC recording is lost and no server takes
    /// it again.
    required: bool,
    source: CallRecordingSource,
    /// The party who asked, for an `on_demand` recording.
    started_by: Option<UserId>,
    session_id: fcp_core::CallId,
    notice: Option<JoinHandle<()>>,
}

/// What a session's row is closed with.
#[derive(Debug, Clone)]
struct SiprecRow {
    id: String,
    tenant: fcp_core::TenantId,
    server: String,
    started: SystemTime,
}

/// Starts, stops and ends the recordings of a node's calls.
pub struct CallRecorder {
    call_manager: Arc<CallManager>,
    media_manager: Option<Arc<MediaManager>>,
    storage: Option<Arc<fcp_core::DynStorage>>,
    active: DashMap<CallId, Active>,
    siprec: std::sync::OnceLock<SiprecClient>,
    /// Each SIPREC session's SIP Call-ID, to the call it records.
    siprec_dialogs: DashMap<String, CallId>,
    on_required_lost: std::sync::OnceLock<RequiredLost>,
    /// Where the SIPREC servers come from when not the platform's rows
    /// alone: the SBC's, its file's beside the rows (`docs/SIPREC.md` S3).
    servers_from: Arc<std::sync::OnceLock<ServerSource>>,
}

/// The recording servers a host keeps for itself, as they are now.
pub type ServerSource = Arc<dyn Fn() -> Vec<RecordingServer> + Send + Sync>;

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
            siprec_dialogs: DashMap::new(),
            on_required_lost: std::sync::OnceLock::new(),
            servers_from: Arc::default(),
        }
    }

    /// Take the SIPREC servers from `source` rather than the platform's
    /// rows (the SBC's merge of its file and the rows). The first call
    /// wins.
    pub fn set_siprec_servers(&self, source: ServerSource) {
        let _ = self.servers_from.set(source);
    }

    /// Let recordings go to SIPREC: the node's SIP client sends the
    /// INVITE, and `media_ip` is the address its media is offered at. The
    /// first call wins.
    pub fn enable_siprec(
        &self,
        uac: Arc<crate::uac::SipUserAgentClient>,
        media_ip: fcp_core::live::Slot<String>,
    ) {
        let down = Arc::new(DashMap::new());
        let probe = (
            Arc::clone(&uac),
            Arc::clone(&down),
            Servers {
                from: Arc::clone(&self.servers_from),
                storage: self.storage.clone(),
            },
        );
        let node_id = self.probe_node_id();
        if self
            .siprec
            .set(SiprecClient {
                uac,
                media_ip,
                down,
            })
            .is_ok()
        {
            if let (Ok(runtime), (uac, down, servers)) =
                (tokio::runtime::Handle::try_current(), probe)
            {
                runtime.spawn(probe_servers(uac, down, servers, node_id));
            }
        }
    }

    /// The name this node's probes are kept under.
    fn probe_node_id(&self) -> String {
        self.call_manager
            .node_id()
            .map(str::to_string)
            .unwrap_or_else(|| "node".to_string())
    }

    /// Send `server` OPTIONS now (`docs/SIPREC.md` §4.5, the admin's test):
    /// what it answered, kept as this node's probe of it. `None` when
    /// SIPREC is off here.
    pub async fn test_server(
        &self,
        server: &RecordingServer,
    ) -> Option<fcp_core::siprec::SiprecServerProbe> {
        let client = self.siprec.get()?;
        let node_id = self.probe_node_id();
        let probe = probe_one(&client.uac, &server.uri, &node_id).await;
        if probe.up {
            client.down.remove(&server.uri);
        } else {
            client
                .down
                .entry(server.uri.clone())
                .or_insert_with(std::time::Instant::now);
        }
        keep_probe(self.storage.as_ref(), &probe).await;
        Some(probe)
    }

    /// What ends a call whose required recording is lost. The first call
    /// wins.
    pub fn set_on_required_lost(&self, end: RequiredLost) {
        let _ = self.on_required_lost.set(end);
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
                tokio::spawn(async move {
                    me.siprec_party_replaced(&call_id, side).await;
                    me.party_joined(&call_id, side).await;
                });
            }));
        let me = Arc::downgrade(self);
        self.call_manager
            .set_on_hold_changed(Arc::new(move |call_id, _held| {
                let Some(me) = me.upgrade() else { return };
                if !me
                    .active
                    .get(&call_id)
                    .is_some_and(|active| active.siprec.is_some())
                {
                    return;
                }
                tokio::spawn(async move { me.siprec_hold_changed(&call_id).await });
            }));
    }

    /// The call's SIPREC session, and what to send it with.
    fn siprec_of(
        &self,
        call_id: &CallId,
    ) -> Option<(
        Arc<crate::siprec::SiprecSession>,
        &SiprecClient,
        Arc<MediaManager>,
    )> {
        let session = self.active.get(call_id)?.siprec.clone()?;
        Some((session, self.siprec.get()?, self.media_manager.clone()?))
    }

    /// Tell the call's recording server it is held or resumed
    /// (`docs/SIPREC.md` §2). Read from the call as it is now, so hooks
    /// that race settle on the last.
    async fn siprec_hold_changed(&self, call_id: &CallId) {
        let Some((session, client, media)) = self.siprec_of(call_id) else {
            return;
        };
        let Some(call) = self.call_manager.get_call(call_id) else {
            return;
        };
        let _ = session
            .set_held(&client.uac, &media, call.held.is_some())
            .await;
    }

    /// Tell the call's recording server who joined it on `side`.
    async fn siprec_party_replaced(&self, call_id: &CallId, side: LegSide) {
        let Some((session, client, media)) = self.siprec_of(call_id) else {
            return;
        };
        let Some(call) = self.call_manager.get_call(call_id) else {
            return;
        };
        let leg = match side {
            LegSide::A => MediaLeg::A,
            LegSide::B => MediaLeg::B,
        };
        let _ = session
            .party_replaced(&client.uac, &media, leg, party_on(&call, side))
            .await;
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

    /// Record `call_id` for `source`, after the tenant's consent step, to
    /// where the tenant's recordings go (`recording_destinations`).
    pub async fn start(
        &self,
        call_id: &CallId,
        source: CallRecordingSource,
        path: RecordingPath,
    ) -> Result<StartedRecording, RecordingError> {
        self.start_as(call_id, source, path, None, None).await
    }

    /// [`Self::start`] to `destinations`, or the tenant's when `None`.
    pub async fn start_to(
        &self,
        call_id: &CallId,
        source: CallRecordingSource,
        path: RecordingPath,
        destinations: Option<Destinations>,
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
            None,
        )
        .await
    }

    async fn start_as(
        &self,
        call_id: &CallId,
        source: CallRecordingSource,
        path: RecordingPath,
        started_by: Option<UserId>,
        destinations: Option<Destinations>,
    ) -> Result<StartedRecording, RecordingError> {
        if destinations.is_some_and(|d| !d.file && !d.siprec) {
            return Err(RecordingError::NoDestination);
        }
        let media = self.media_manager.clone().ok_or(RecordingError::NoMedia)?;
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
        let policy = self.compliance_policy(&tenant).await;
        // What started it says where it goes; else the tenant does.
        let destinations =
            destinations.unwrap_or_else(|| Destinations::from_list(&policy.recording_destinations));
        if !destinations.file && !destinations.siprec {
            return Err(RecordingError::NoDestination);
        }

        // The servers to record to, found before anyone is told: none, and
        // SIPREC alone is refused at once; beside a file, the file goes on.
        let mut siprec_outcome = None;
        let servers = if destinations.siprec {
            match self.siprec_servers(Some(&tenant)).await {
                Ok(servers) => servers,
                Err(e) if destinations.file => {
                    siprec_outcome = Some(SiprecOutcome::Failed {
                        reason: e.to_string(),
                    });
                    Vec::new()
                }
                Err(e) => return Err(e),
            }
        } else {
            Vec::new()
        };
        let required = servers.iter().any(|s| s.required);

        // Claim the call before the first await: a second start while this
        // one announces is refused, and a start abandoned midway releases it.
        match self.active.entry(*call_id) {
            Entry::Occupied(_) => return Err(RecordingError::AlreadyRecording),
            Entry::Vacant(slot) => {
                slot.insert(Active {
                    started: false,
                    recording: None,
                    siprec: None,
                    siprec_row: None,
                    required,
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

        // SIPREC first: a required recording no server takes ends the call
        // before a file is begun, and a file that cannot begin stops the
        // session it would have gone beside.
        let mut siprec_session = None;
        let mut attempts = Vec::new();
        if !servers.is_empty() {
            let call = self.call_manager.get_call(call_id).unwrap_or(call);
            match self
                .start_siprec_any(&media, &call, &session_id, &servers, &mut attempts)
                .await
            {
                Ok(session) => {
                    siprec_outcome = Some(SiprecOutcome::Recording {
                        server: session.0.server().to_string(),
                        sip_call_id: session.0.sip_call_id(),
                    });
                    siprec_session = Some(session);
                }
                Err(reason) if required => {
                    warn!(call_id = %call_id, tenant_id = %tenant, reason = %reason,
                        "No recording server took a call whose recording is required; ending it");
                    self.siprec_failed(tenant, *call_id, &reason, true, false, attempts)
                        .await;
                    self.required_lost(*call_id, &reason);
                    return Err(RecordingError::Required(reason));
                }
                Err(reason) if destinations.file => {
                    warn!(call_id = %call_id, reason = %reason,
                        "No recording server took the call; it is recorded to a file alone");
                    siprec_outcome = Some(SiprecOutcome::Failed { reason });
                }
                Err(reason) => {
                    self.siprec_failed(tenant, *call_id, &reason, false, false, attempts)
                        .await;
                    return Err(RecordingError::Siprec(reason));
                }
            }
        }

        let recorded = if destinations.file {
            match self
                .start_file(
                    &media,
                    call_id,
                    &session_id,
                    tenant,
                    source,
                    consent,
                    &relative,
                    siprec_session.is_some(),
                )
                .await
            {
                Ok(recorded) => Some(recorded),
                Err(e) => {
                    if let (Some((session, _)), Some(client)) =
                        (siprec_session.take(), self.siprec.get())
                    {
                        session.stop(&client.uac, &media).await;
                    }
                    return Err(e);
                }
            }
        } else {
            None
        };
        let file_row = recorded.as_ref().map(|(row, _)| row.id);
        if let Some(SiprecOutcome::Failed { reason }) = &siprec_outcome {
            if siprec_session.is_none() {
                for attempt in &mut attempts {
                    attempt.recording_id = file_row;
                }
                self.siprec_failed(tenant, *call_id, reason, false, true, attempts)
                    .await;
                attempts = Vec::new();
            }
        }
        let siprec_row = match &siprec_session {
            Some((session, server)) => Some(
                self.siprec_taken(tenant, *call_id, session, server, file_row, attempts)
                    .await,
            ),
            None => None,
        };
        let siprec_session = siprec_session.map(|(session, _)| session);

        let notice = plan.notice_interval.map(|every| {
            spawn_notice(
                Arc::clone(&self.call_manager),
                Arc::clone(&media),
                *call_id,
                session_id,
                every,
            )
        });
        if let Some(session) = &siprec_session {
            self.siprec_dialogs.insert(session.sip_call_id(), *call_id);
        }
        if let Some(mut active) = self.active.get_mut(call_id) {
            active.started = true;
            active.recording = recorded.as_ref().map(|(row, _)| row.id);
            active.siprec = siprec_session;
            active.siprec_row = siprec_row;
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
            siprec = ?siprec_outcome,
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
            siprec: siprec_outcome,
        })
    }

    /// The tenant's compliance policy, or the defaults when it has none or
    /// it cannot be read.
    async fn compliance_policy(&self, tenant: &fcp_core::TenantId) -> CompliancePolicy {
        let Some(store) = self.storage.as_ref().and_then(|s| s.compliance_store()) else {
            return CompliancePolicy::defaults(*tenant);
        };
        match store.get_compliance_policy(tenant).await {
            Ok(Some(policy)) => policy,
            Ok(None) => CompliancePolicy::defaults(*tenant),
            Err(e) => {
                warn!(tenant_id = %tenant, error = %e, "Could not read the tenant's compliance policy; using the defaults");
                CompliancePolicy::defaults(*tenant)
            }
        }
    }

    /// Begin the call's file and its row.
    #[allow(clippy::too_many_arguments)]
    async fn start_file(
        &self,
        media: &Arc<MediaManager>,
        call_id: &CallId,
        session_id: &fcp_core::CallId,
        tenant: fcp_core::TenantId,
        source: CallRecordingSource,
        consent: RecordingConsent,
        relative: &str,
        siprec: bool,
    ) -> Result<(CallRecording, String), RecordingError> {
        let core_call_id = fcp_core::CallId::from_uuid(*call_id.as_uuid());
        media
            .start_recording(session_id, relative.to_string())
            .await
            .map_err(|e| RecordingError::Media(e.to_string()))?;
        let file = media.recording_file(relative);

        // A recording with no row cannot be found by retention, a hold or
        // an erasure: without one, it does not go ahead.
        let mut row =
            CallRecording::starting(tenant, core_call_id.to_string(), source, file.clone());
        row.consent = consent;
        row.node_id = self.call_manager.node_id().map(str::to_string);
        if siprec {
            row.destinations = vec!["file".to_string(), "siprec".to_string()];
        }
        if let Some(store) = self.storage.as_ref().and_then(|s| s.call_recording_store()) {
            if let Err(e) = store.create_call_recording(&row).await {
                let _ = media.stop_recording(session_id).await;
                let _ = tokio::fs::remove_file(&file).await;
                return Err(RecordingError::NotRegistered(e.to_string()));
            }
        }
        let path = file.clone();
        let _ = self
            .call_manager
            .update_call(call_id, |c| c.recording_path = Some(path));
        Ok((row, file))
    }

    /// The enabled SIPREC servers a call of `tenant` may record to, in the
    /// order they are tried: [`Servers::for_tenant`]'s, those known to be
    /// down (`docs/SIPREC.md` §4.2) last.
    pub async fn siprec_servers(
        &self,
        tenant: Option<&fcp_core::TenantId>,
    ) -> Result<Vec<RecordingServer>, RecordingError> {
        let Some(client) = self.siprec.get() else {
            return Err(RecordingError::NoRecordingServer);
        };
        let source = Servers {
            from: Arc::clone(&self.servers_from),
            storage: self.storage.clone(),
        };
        let mut servers = source
            .for_tenant(tenant)
            .await
            .map_err(|e| RecordingError::Siprec(format!("the servers could not be read: {e}")))?;
        // Stable: the source's order kept among those up, and among those down.
        servers.sort_by_key(|s| client.down.contains_key(&s.uri));
        if servers.is_empty() {
            return Err(RecordingError::NoRecordingServer);
        }
        Ok(servers)
    }

    /// Bring up a SIPREC session for `call` with the first of `servers`
    /// that takes it; why none did, when none does.
    async fn start_siprec_any(
        &self,
        media: &Arc<MediaManager>,
        call: &fcp_b2bua_core::Call,
        session_id: &fcp_core::CallId,
        servers: &[RecordingServer],
        attempts: &mut Vec<SiprecSessionRecord>,
    ) -> Result<(Arc<crate::siprec::SiprecSession>, RecordingServer), String> {
        let client = self.siprec.get().expect("servers mean SIPREC is on");
        let mut reasons = Vec::with_capacity(servers.len());
        for server in servers {
            let mut attempt = SiprecSessionRecord::new(
                call.tenant_id,
                fcp_core::CallId::from_uuid(*call.id.as_uuid()).to_string(),
                server,
            );
            attempt.node_id = self.call_manager.node_id().map(str::to_string);
            match self.start_siprec(media, call, session_id, server).await {
                Ok(session) => {
                    client.down.remove(&server.uri);
                    return Ok((Arc::new(session), server.clone()));
                }
                Err(e) => {
                    if e.server_down() {
                        client
                            .down
                            .insert(server.uri.clone(), std::time::Instant::now());
                    }
                    warn!(call_id = %call.id, server = %server.uri, error = %e,
                        "A recording server did not take the call");
                    crate::siprec::SiprecCounters::global().refused();
                    attempt.outcome = SiprecSessionOutcome::Failed;
                    attempt.reason = Some(e.to_string());
                    attempt.ended_at = Some(SystemTime::now());
                    attempts.push(attempt);
                    reasons.push(format!("{}: {e}", server.name));
                }
            }
        }
        Err(reasons.join("; "))
    }

    /// Keep `rows` (servers that refused, and any session), warning of a
    /// row that cannot be written: the recording goes on without it.
    async fn keep_siprec_rows(&self, rows: &[SiprecSessionRecord]) {
        let Some(store) = self.storage.as_ref().and_then(|s| s.call_recording_store()) else {
            return;
        };
        for row in rows {
            if let Err(e) = store.create_siprec_session(row).await {
                warn!(call_id = %row.call_id, server = %row.server_uri, error = %e,
                    "Could not keep a SIPREC session's row");
            }
        }
    }

    /// `server` took the call: its row and those of the servers that
    /// refused before it kept, the session counted and announced.
    async fn siprec_taken(
        &self,
        tenant: fcp_core::TenantId,
        call_id: CallId,
        session: &crate::siprec::SiprecSession,
        server: &RecordingServer,
        recording_id: Option<RecordingId>,
        mut rows: Vec<SiprecSessionRecord>,
    ) -> SiprecRow {
        let core_call_id = fcp_core::CallId::from_uuid(*call_id.as_uuid());
        let mut row = SiprecSessionRecord::new(tenant, core_call_id.to_string(), server);
        row.node_id = self.call_manager.node_id().map(str::to_string);
        row.sip_call_id = Some(session.sip_call_id());
        row.session_id = Some(session.ids().await.session_id);
        for r in rows.iter_mut() {
            r.recording_id = recording_id;
        }
        row.recording_id = recording_id;
        rows.push(row.clone());
        self.keep_siprec_rows(&rows).await;
        crate::siprec::SiprecCounters::global().started();
        self.publish(PlatformEvent::Recording(RecordingEvent::SiprecStarted {
            session: row.id.clone(),
            call_id: core_call_id,
            tenant_id: tenant,
            server: server.name.clone(),
            server_uri: server.uri.clone(),
            sip_call_id: session.sip_call_id(),
            recording_id: recording_id.map(|r| r.to_string()),
            timestamp: SystemTime::now(),
        }));
        SiprecRow {
            id: row.id,
            tenant,
            server: server.name.clone(),
            started: row.started_at,
        }
    }

    /// No server took the call: the refusals kept, counted and announced.
    async fn siprec_failed(
        &self,
        tenant: fcp_core::TenantId,
        call_id: CallId,
        reason: &str,
        required: bool,
        file: bool,
        rows: Vec<SiprecSessionRecord>,
    ) {
        self.keep_siprec_rows(&rows).await;
        crate::siprec::SiprecCounters::global().unrecorded();
        self.publish(PlatformEvent::Recording(RecordingEvent::SiprecFailed {
            call_id: fcp_core::CallId::from_uuid(*call_id.as_uuid()),
            tenant_id: tenant,
            reason: reason.to_string(),
            required,
            file,
            timestamp: SystemTime::now(),
        }));
    }

    /// A session ended, by the node or its server: its row closed, counted
    /// and announced. The forks' counters are read before they go.
    async fn siprec_over(
        &self,
        call_id: CallId,
        session: &crate::siprec::SiprecSession,
        row: Option<SiprecRow>,
        by_server: bool,
        packets: u64,
    ) {
        crate::siprec::SiprecCounters::global().ended(by_server, packets);
        let Some(row) = row else { return };
        let ended_at = SystemTime::now();
        let (outcome, reason) = if by_server {
            (
                SiprecSessionOutcome::ServerEnded,
                Some("the recording server sent BYE"),
            )
        } else {
            (SiprecSessionOutcome::Ended, None)
        };
        if let Some(store) = self.storage.as_ref().and_then(|s| s.call_recording_store()) {
            if let Err(e) = store
                .finish_siprec_session(&row.id, ended_at, outcome, reason, packets)
                .await
            {
                warn!(call_id = %call_id, server = %session.server(), error = %e,
                    "Could not close a SIPREC session's row");
            }
        }
        self.publish(PlatformEvent::Recording(RecordingEvent::SiprecEnded {
            session: row.id,
            call_id: fcp_core::CallId::from_uuid(*call_id.as_uuid()),
            tenant_id: row.tenant,
            server: row.server,
            by: if by_server { "server" } else { "node" }.to_string(),
            duration_ms: ended_at
                .duration_since(row.started)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            packets,
            timestamp: ended_at,
        }));
    }

    /// Bring up a SIPREC session for `call` with `server`.
    async fn start_siprec(
        &self,
        media: &Arc<MediaManager>,
        call: &fcp_b2bua_core::Call,
        session_id: &fcp_core::CallId,
        server: &RecordingServer,
    ) -> Result<crate::siprec::SiprecSession, crate::siprec::SiprecError> {
        let client = self.siprec.get().expect("a server means SIPREC is on");
        // SRTP over TLS; plain otherwise, unless the server says never.
        let secure = fcp_core::siprec::uri_is_tls(&server.uri);
        if !secure && server.srtp == fcp_core::siprec::SiprecSrtp::Required {
            return Err(crate::siprec::SiprecError::Plain);
        }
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
        let mut callee = party_on(call, LegSide::B);
        callee.aor = dialed.or(callee.aor);
        let recorded = crate::siprec::Recorded {
            media_session: *session_id,
            caller: party_on(call, LegSide::A),
            callee,
            media_ip,
            account: server
                .auth
                .as_ref()
                .and_then(|a| Some((a.username.clone(), a.password.clone()?))),
        };
        crate::siprec::SiprecSession::start(&client.uac, media, &server.uri, secure, &recorded)
            .await
    }

    /// Whether `sip_call_id` is one of this node's SIPREC sessions, which
    /// its server has just ended with a BYE (answered by the caller). The
    /// recording moves to another server, or ends, on a task of its own.
    pub fn siprec_hung_up(self: &Arc<Self>, sip_call_id: &str) -> bool {
        let Some((_, call_id)) = self.siprec_dialogs.remove(sip_call_id) else {
            return false;
        };
        let me = Arc::clone(self);
        let sip_call_id = sip_call_id.to_string();
        crate::spawn_here(async move { me.server_left(call_id, &sip_call_id).await });
        true
    }

    /// The server recording `call_id` left: the next that takes the call
    /// records it; if none does, a required recording ends the call, and a
    /// recording with no file is over.
    async fn server_left(&self, call_id: CallId, sip_call_id: &str) {
        let Some(media) = self.media_manager.clone() else {
            return;
        };
        let (session, row, required, file_row) = match self.active.get_mut(&call_id) {
            Some(mut active)
                if active
                    .siprec
                    .as_ref()
                    .is_some_and(|s| s.sip_call_id() == sip_call_id) =>
            {
                (
                    active.siprec.take(),
                    active.siprec_row.take(),
                    active.required,
                    active.recording,
                )
            }
            _ => return,
        };
        let Some(session) = session else { return };
        let left = session.server().to_string();
        let session_id = session.media_session();
        let packets = forked_packets(&session, &media).await;
        session.ended_by_server(&media).await;
        self.siprec_over(call_id, &session, row, true, packets)
            .await;
        let Some(call) = self
            .call_manager
            .get_call(&call_id)
            .filter(|c| !c.state.is_terminal())
        else {
            return;
        };
        let servers: Vec<RecordingServer> = match self.siprec_servers(Some(&call.tenant_id)).await {
            Ok(servers) => servers.into_iter().filter(|s| s.uri != left).collect(),
            Err(_) => Vec::new(),
        };
        let mut attempts = Vec::new();
        let outcome = if servers.is_empty() {
            Err(format!(
                "{left} ended the recording and no other server is configured"
            ))
        } else {
            self.start_siprec_any(&media, &call, &session_id, &servers, &mut attempts)
                .await
                .map_err(|reasons| format!("{left} ended the recording; {reasons}"))
        };
        let tenant = call.tenant_id;
        match outcome {
            Ok((session, server)) => {
                info!(call_id = %call_id, from = %left, to = %session.server(),
                    "The recording moved to another server");
                let sip_call_id = session.sip_call_id();
                if !self.active.contains_key(&call_id) {
                    // Stopped meanwhile.
                    if let Some(client) = self.siprec.get() {
                        session.stop(&client.uac, &media).await;
                    }
                    return;
                }
                let row = self
                    .siprec_taken(tenant, call_id, &session, &server, file_row, attempts)
                    .await;
                match self.active.get_mut(&call_id) {
                    Some(mut active) => {
                        active.siprec = Some(session);
                        active.siprec_row = Some(row);
                        self.siprec_dialogs.insert(sip_call_id, call_id);
                    }
                    None => {
                        // Stopped while its row was written.
                        let packets = forked_packets(&session, &media).await;
                        if let Some(client) = self.siprec.get() {
                            session.stop(&client.uac, &media).await;
                        }
                        self.siprec_over(call_id, &session, Some(row), false, packets)
                            .await;
                    }
                }
            }
            Err(reason) if required => {
                warn!(call_id = %call_id, reason = %reason,
                    "The recording server left a call whose recording is required; ending it");
                self.siprec_failed(tenant, call_id, &reason, true, file_row.is_some(), attempts)
                    .await;
                self.required_lost(call_id, &reason);
            }
            Err(reason) => {
                warn!(call_id = %call_id, reason = %reason, "The call's SIPREC recording ended");
                self.siprec_failed(
                    tenant,
                    call_id,
                    &reason,
                    false,
                    file_row.is_some(),
                    attempts,
                )
                .await;
                // A recording that was SIPREC alone is over.
                self.active.remove_if(&call_id, |_, active| {
                    active.recording.is_none() && active.siprec.is_none()
                });
            }
        }
    }

    /// End `call_id`: its recording was required and is lost.
    fn required_lost(&self, call_id: CallId, reason: &str) {
        match self.on_required_lost.get() {
            Some(end) => end(call_id, reason.to_string()),
            None => {
                warn!(call_id = %call_id, "A required recording was lost and nothing here can end the call")
            }
        }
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
        if let Some(session) = &active.siprec {
            self.siprec_dialogs.remove(&session.sip_call_id());
        }
        if let (Some(session), Some(client)) = (active.siprec, self.siprec.get()) {
            let packets = forked_packets(&session, media).await;
            session.stop(&client.uac, media).await;
            self.siprec_over(*call_id, &session, active.siprec_row, false, packets)
                .await;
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

/// The platform's enabled SIPREC recording servers.
/// Where a recorder's servers come from: its host's list, else the
/// platform's rows, else none.
struct Servers {
    from: Arc<std::sync::OnceLock<ServerSource>>,
    storage: Option<Arc<fcp_core::DynStorage>>,
}

fn servers_of(rows: Vec<fcp_core::siprec::StoredSiprec>) -> Vec<RecordingServer> {
    rows.into_iter()
        .filter_map(|s| match s.entry {
            fcp_core::siprec::SiprecEntry::Server(server) if server.enabled => Some(server),
            _ => None,
        })
        .collect()
}

impl Servers {
    /// The enabled servers a call of `tenant` may record to, in order: a
    /// host's own list ([`CallRecorder::set_siprec_servers`]) by priority;
    /// else the tenant's own servers by priority, then the platform's
    /// offered to tenants (`docs/SIPREC.md` §7, Q4) by priority. With no
    /// tenant, the platform's alone, offered or not.
    async fn for_tenant(
        &self,
        tenant: Option<&fcp_core::TenantId>,
    ) -> anyhow::Result<Vec<RecordingServer>> {
        use fcp_core::storage::TrunkStore;
        let mut servers = match (self.from.get(), &self.storage) {
            (Some(source), _) => {
                let mut own: Vec<_> = source().into_iter().filter(|s| s.enabled).collect();
                own.sort_by_key(|s| s.priority);
                return Ok(own);
            }
            (None, Some(storage)) => {
                let mut platform = servers_of(storage.list_siprec().await?);
                platform.sort_by_key(|s| s.priority);
                match tenant {
                    None => platform,
                    Some(tenant) => {
                        let mut own = servers_of(storage.list_tenant_siprec(Some(tenant)).await?);
                        own.sort_by_key(|s| s.priority);
                        own.extend(platform.into_iter().filter(|s| s.offered));
                        own
                    }
                }
            }
            (None, None) => Vec::new(),
        };
        // A URI named twice is tried once.
        let mut seen = std::collections::HashSet::new();
        servers.retain(|s| seen.insert(s.uri.clone()));
        Ok(servers)
    }

    /// Every enabled server, the platform's and every tenant's: what the
    /// probe sends OPTIONS to.
    async fn every(&self) -> anyhow::Result<Vec<RecordingServer>> {
        use fcp_core::storage::TrunkStore;
        match (self.from.get(), &self.storage) {
            (Some(source), _) => Ok(source().into_iter().filter(|s| s.enabled).collect()),
            (None, Some(storage)) => {
                let mut all = servers_of(storage.list_siprec().await?);
                all.extend(servers_of(storage.list_tenant_siprec(None).await?));
                Ok(all)
            }
            (None, None) => Ok(Vec::new()),
        }
    }
}

/// Send each recording server OPTIONS once a minute: one that answers
/// (anything at all) is up, one that does not is tried last until it does.
/// Send `uri` OPTIONS: whether it answered, with what, how fast.
async fn probe_one(
    uac: &crate::uac::SipUserAgentClient,
    uri: &str,
    node_id: &str,
) -> fcp_core::siprec::SiprecServerProbe {
    let started = std::time::Instant::now();
    let (up, status, error) = match sip_core::SipUri::parse(uri) {
        Err(_) => (false, None, Some("the URI is not a SIP URI".to_string())),
        Ok(parsed) => {
            let target = sip_uac::integrated::RequestTarget::Uri(parsed);
            match tokio::time::timeout(PROBE_TIMEOUT, uac.inner().ping_options(target)).await {
                Ok(Ok(response)) => (true, Some(response.start_line().code()), None),
                Ok(Err(e)) => (false, None, Some(e.to_string())),
                Err(_) => (false, None, Some("no answer to OPTIONS".to_string())),
            }
        }
    };
    let now = SystemTime::now();
    fcp_core::siprec::SiprecServerProbe {
        node_id: node_id.to_string(),
        server_uri: uri.to_string(),
        up,
        status,
        latency_ms: up.then(|| started.elapsed().as_millis() as u64),
        error,
        checked_at: now,
        since: now,
    }
}

/// Keep a probe for the admin; a probe not kept is only logged.
async fn keep_probe(
    storage: Option<&Arc<fcp_core::DynStorage>>,
    probe: &fcp_core::siprec::SiprecServerProbe,
) {
    if let Some(store) = storage.and_then(|s| s.call_recording_store()) {
        if let Err(e) = store.put_siprec_probe(probe).await {
            debug!(server = %probe.server_uri, error = %e, "A recording server's probe was not kept");
        }
    }
}

async fn probe_servers(
    uac: Arc<crate::uac::SipUserAgentClient>,
    down: Arc<DashMap<String, std::time::Instant>>,
    source: Servers,
    node_id: String,
) {
    let mut every = tokio::time::interval(PROBE_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let servers = match source.every().await {
            Ok(servers) => servers,
            Err(e) => {
                debug!(error = %e, "Recording servers not read for their probe");
                continue;
            }
        };
        for server in servers {
            let probe = probe_one(&uac, &server.uri, &node_id).await;
            keep_probe(source.storage.as_ref(), &probe).await;
            let answered = probe.up;
            let was_down = down.contains_key(&server.uri);
            match (answered, was_down) {
                (true, true) => {
                    down.remove(&server.uri);
                    info!(server = %server.uri, "A recording server answers again");
                }
                (false, false) => {
                    down.insert(server.uri.clone(), std::time::Instant::now());
                    warn!(server = %server.uri, "A recording server does not answer OPTIONS");
                }
                _ => {}
            }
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

/// Who is on `side` of `call`, for SIPREC metadata.
fn party_on(call: &fcp_b2bua_core::Call, side: LegSide) -> crate::siprec::Party {
    let leg = match side {
        LegSide::A => Some(&call.a_leg),
        LegSide::B => call.b_leg.as_ref(),
    };
    crate::siprec::Party {
        aor: leg.map(|l| l.remote_uri.clone()).filter(|u| !u.is_empty()),
        name: leg.and_then(|l| l.remote_display_name.clone()),
    }
}

/// The packets a session's forks have sent, both streams.
async fn forked_packets(session: &crate::siprec::SiprecSession, media: &MediaManager) -> u64 {
    session
        .counters(media)
        .await
        .iter()
        .map(|c| c.packets_sent)
        .sum()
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
