//! Cluster-aware conference placement for the B2BUA.
//!
//! Implements [`fcp_sip::ConferenceNodeSelector`] on top of the conference
//! registry (which nodes host a room, with how many participants) and live
//! cluster membership: a new participant stays on a node already hosting
//! the room while that node is under `conference_node_capacity`, otherwise
//! goes to the least-loaded conference node, preferring this node's region
//! at every step and, for a video meeting, the node with the most video
//! budget left for its codecs. See `docs/DISTRIBUTED_CONFERENCING.md`,
//! `docs/MULTI_REGION.md` and `docs/VIDEO_CONFERENCING.md` §9.3.

use dashmap::DashMap;
use fcp_cluster::{
    choose_conference_node, choose_webinar_node, ClusterMember, ConferenceRegistry, RoomRecord,
    VideoNeed,
};
use fcp_core::TenantId;
use fcp_sip::ConferenceVideoNeed;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::{debug, warn};

pub struct ClusterConferenceSelector {
    registry: ConferenceRegistry,
    members: Arc<DashMap<String, ClusterMember>>,
    /// `[b2bua] conference_node_capacity`, live (`set_limits`).
    capacity: AtomicUsize,
    /// Percent of `capacity` a webinar's stage takes of its attendees
    /// before they go to edges (`docs/WEBINARS.md` §2.7); live.
    stage_share_percent: AtomicU8,
    /// This node's region, as its settings say now
    /// (`docs/LIVE_SETTINGS.md` L5): participants it places are joining
    /// from here.
    local_region: Box<dyn Fn() -> Option<String> + Send + Sync>,
    /// Every address a participant was placed on: a conference node's,
    /// so one no live member has is a node that has gone.
    placed_on: DashMap<String, ()>,
}

impl ClusterConferenceSelector {
    pub fn new(
        registry: ConferenceRegistry,
        members: Arc<DashMap<String, ClusterMember>>,
        capacity: usize,
        local_region: impl Fn() -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            registry,
            members,
            capacity: AtomicUsize::new(capacity),
            stage_share_percent: AtomicU8::new(DEFAULT_STAGE_SHARE_PERCENT),
            local_region: Box::new(local_region),
            placed_on: DashMap::new(),
        }
    }
}

/// What a webinar's stage takes of `conference_node_capacity` unless told.
pub const DEFAULT_STAGE_SHARE_PERCENT: u8 = 50;

impl ClusterConferenceSelector {
    /// Set the stage's share (`[b2bua] conference_webinar_stage_share`).
    pub fn with_stage_share_percent(self, percent: u8) -> Self {
        self.stage_share_percent
            .store(percent.min(100), Ordering::Relaxed);
        self
    }

    /// Change the capacity and the stage's share for the placements that
    /// follow (`docs/CONFIGURATION_IN_DATABASE.md` C5).
    pub fn set_limits(&self, capacity: usize, stage_share_percent: u8) {
        self.capacity.store(capacity, Ordering::Relaxed);
        self.stage_share_percent
            .store(stage_share_percent.min(100), Ordering::Relaxed);
    }
}

#[async_trait::async_trait]
impl fcp_sip::ConferenceNodeSelector for ClusterConferenceSelector {
    async fn select_conference_node(
        &self,
        tenant_id: &TenantId,
        room_number: &str,
        video: Option<&ConferenceVideoNeed>,
        webinar: bool,
    ) -> Option<String> {
        let record = match self
            .registry
            .room(&tenant_id.to_string(), room_number)
            .await
        {
            Ok(r) => r,
            Err(e) => {
                warn!(error = %e, room = %room_number, "Conference registry lookup failed; placing by load only");
                RoomRecord::default()
            }
        };
        let hosts = &record.hosts;
        let members: Vec<ClusterMember> = self.members.iter().map(|e| e.value().clone()).collect();
        let need = video.map(|v| VideoNeed::of(v.codecs.clone()));
        let capacity = self.capacity.load(Ordering::Relaxed);
        let stage_share_percent = self.stage_share_percent.load(Ordering::Relaxed);
        let local_region = (self.local_region)();
        let pick = if webinar {
            choose_webinar_node(
                &record,
                &members,
                capacity,
                stage_share_percent,
                local_region.as_deref(),
                need.as_ref(),
            )
        } else {
            choose_conference_node(
                hosts,
                &members,
                capacity,
                local_region.as_deref(),
                need.as_ref(),
            )
        }?;
        debug!(
            room = %room_number,
            node = %pick.node_id,
            video = ?need.as_ref().map(|n| &n.codecs),
            video_budget_left = ?need.as_ref().and_then(|n| pick.video_budget_left_for(n)),
            node_region = pick.region.as_deref().unwrap_or("-"),
            local_region = local_region.as_deref().unwrap_or("-"),
            hosting = hosts.len(),
            webinar,
            stage = record.stage.as_deref().unwrap_or("-"),
            capacity,
            "Conference participant placed"
        );
        let host = pick.sip_address.to_string();
        self.placed_on.insert(host.clone(), ());
        Some(host)
    }

    async fn conference_node_gone(&self, host: &str) -> bool {
        self.placed_on.contains_key(host)
            && !self
                .members
                .iter()
                .any(|m| m.value().sip_address.to_string() == host)
    }

    async fn rescue_ticket(
        &self,
        tenant_id: &fcp_core::TenantId,
        room_number: &str,
        call_id: &uuid::Uuid,
    ) -> Option<String> {
        match self
            .registry
            .take_rescue_ticket(&tenant_id.to_string(), room_number, &call_id.to_string())
            .await
        {
            Ok(ticket) => ticket,
            Err(e) => {
                tracing::warn!(error = %e, room = %room_number, "A caller's migration ticket could not be read; they join afresh");
                None
            }
        }
    }
}
