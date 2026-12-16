//! QueueManager — central runtime state for the ACD/Queue service.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use chrono::Datelike;
use dashmap::DashMap;
use std::collections::{HashSet, VecDeque};
use tokio_util::sync::CancellationToken;

use fcp_core::storage::{QueueStore, StoredAgent, StoredQueueSnapshot};
use fcp_core::TenantId;
use fcp_events::EventPublisher;
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

use crate::config::{QueueConfig, QueueSystemConfig};
use crate::distribution::{self, DistributionPlan};
use crate::events;

use crate::types::{
    Agent, AgentKey, AgentState, AgentStats, CampaignCallOutcome, CampaignNumber, CampaignStats,
    Queue, QueueKey, QueueStats, QueuedCall,
};

/// Runtime queue definition with explicit tenant ownership.
#[derive(Debug, Clone)]
pub struct TenantQueueDefinition {
    pub name: String,
    pub tenant_id: TenantId,
    pub config: QueueConfig,
}

impl TenantQueueDefinition {
    pub fn key(&self) -> QueueKey {
        QueueKey::new(self.tenant_id, self.name.clone())
    }
}

/// Central manager for all queues, agents, and call distribution.
///
/// Thread-safe via `DashMap` — can be shared across tokio tasks.
#[derive(Clone)]
pub struct QueueManager {
    /// Queue name → Queue runtime state.
    queues: Arc<DashMap<QueueKey, Queue>>,
    /// Agent ID → Agent runtime state.
    agents: Arc<DashMap<AgentKey, Agent>>,
    /// Optional event publisher for queue events.
    events: Option<Arc<dyn EventPublisher>>,
    /// Round-robin counters per queue.
    round_robin_counters: Arc<DashMap<QueueKey, AtomicUsize>>,
    /// System configuration.
    config: Arc<parking_lot::RwLock<QueueSystemConfig>>,
    /// Extension → queue name mapping for fast INVITE dispatch.
    extension_map: Arc<DashMap<(TenantId, String), QueueKey>>,
    /// Per-queue counters for daily stats.
    calls_handled_today: Arc<DashMap<QueueKey, u64>>,
    calls_abandoned_today: Arc<DashMap<QueueKey, u64>>,
    calls_within_sl: Arc<DashMap<QueueKey, u64>>,
    calls_offered_today: Arc<DashMap<QueueKey, u64>>,
    /// Queues told their service level is under its warning threshold and
    /// not yet that it recovered.
    sla_warned: Arc<dashmap::DashSet<QueueKey>>,
    /// Optional persistent store for agent state.
    queue_store: Option<Arc<dyn QueueStore>>,
    /// In-memory ring buffer of stats snapshots per queue (max 1440 = 24h at 1-min intervals).
    stats_history: Arc<DashMap<QueueKey, VecDeque<StoredQueueSnapshot>>>,
    /// Cancellation tokens for active wrap-up timers, keyed by agent ID.
    wrap_up_cancels: Arc<DashMap<AgentKey, CancellationToken>>,
    /// Campaign dial lists per queue (queue_name → remaining numbers).
    campaign_numbers: Arc<DashMap<QueueKey, VecDeque<CampaignNumber>>>,
    /// Active campaign dials per queue (queue_name → set of destinations currently ringing).
    campaign_active_dials: Arc<DashMap<QueueKey, HashSet<String>>>,
    /// Campaign statistics per queue.
    campaign_stats: Arc<DashMap<QueueKey, CampaignStats>>,
    /// Whether each campaign is running (queue_name → running).
    campaign_running: Arc<DashMap<QueueKey, bool>>,
    /// Optional presence checker for DND/busy filtering during agent selection.
    presence_checker: Arc<parking_lot::RwLock<Option<Arc<dyn crate::types::PresenceChecker>>>>,
}

impl QueueManager {
    /// Create a new QueueManager from configuration.
    pub fn new(
        config: QueueSystemConfig,
        events: Option<Arc<dyn EventPublisher>>,
        tenant_id: TenantId,
    ) -> Self {
        let queues = Arc::new(DashMap::new());
        let extension_map = Arc::new(DashMap::new());
        let round_robin_counters = Arc::new(DashMap::new());
        let calls_handled_today = Arc::new(DashMap::new());
        let calls_abandoned_today = Arc::new(DashMap::new());
        let calls_within_sl = Arc::new(DashMap::new());
        let calls_offered_today = Arc::new(DashMap::new());

        // Initialize queues from config
        for (name, queue_config) in &config.queues {
            let key = QueueKey::new(tenant_id, name.clone());
            let queue = Queue::new(name.clone(), tenant_id, queue_config.clone());
            extension_map.insert((tenant_id, queue_config.extension.clone()), key.clone());
            round_robin_counters.insert(key.clone(), AtomicUsize::new(0));
            calls_handled_today.insert(key.clone(), 0);
            calls_abandoned_today.insert(key.clone(), 0);
            calls_within_sl.insert(key.clone(), 0);
            calls_offered_today.insert(key.clone(), 0);
            queues.insert(key, queue);
        }

        Self {
            queues,
            agents: Arc::new(DashMap::new()),
            events,
            round_robin_counters,
            config: Arc::new(parking_lot::RwLock::new(config)),
            extension_map,
            calls_handled_today,
            calls_abandoned_today,
            calls_within_sl,
            calls_offered_today,
            sla_warned: Default::default(),
            queue_store: None,
            stats_history: Arc::new(DashMap::new()),
            wrap_up_cancels: Arc::new(DashMap::new()),
            campaign_numbers: Arc::new(DashMap::new()),
            campaign_active_dials: Arc::new(DashMap::new()),
            campaign_stats: Arc::new(DashMap::new()),
            campaign_running: Arc::new(DashMap::new()),
            presence_checker: Arc::new(parking_lot::RwLock::new(None)),
        }
    }

    /// Set a presence checker for DND/busy filtering during agent selection.
    ///
    /// Takes `&self` so it can be called after the manager is wrapped in `Arc`.
    pub fn set_presence_checker(&self, checker: Arc<dyn crate::types::PresenceChecker>) {
        *self.presence_checker.write() = Some(checker);
    }

    /// Set the persistent store for agent state.
    pub fn set_queue_store(&mut self, store: Arc<dyn QueueStore>) {
        self.queue_store = Some(store);
    }

    /// Check if a dialed extension maps to a queue inside the given tenant.
    pub fn get_queue_for_extension_in_tenant(
        &self,
        tenant_id: &TenantId,
        extension: &str,
    ) -> Option<QueueKey> {
        self.extension_map
            .get(&(*tenant_id, extension.to_string()))
            .map(|queue_name| queue_name.clone())
    }

    /// Check if the queue system is enabled.
    pub fn is_enabled(&self) -> bool {
        self.config.read().enabled
    }

    /// Get a reference to the event publisher (for use in external distribution loops).
    pub fn events_ref(&self) -> Option<Arc<dyn EventPublisher>> {
        self.events.clone()
    }

    /// Escalate call priorities for a queue based on wait time.
    pub fn escalate_priorities(&self, queue_name: &QueueKey) {
        if let Some(mut queue) = self.queues.get_mut(queue_name) {
            let interval = queue.config.priority_escalation_secs;
            queue.escalate_priorities(interval);
        }
    }

    /// Check if a queue is currently open based on its schedule.
    /// Returns true if no schedule is configured (always open) or if the
    /// current time falls within one of the schedule entries.
    pub fn is_queue_open(&self, queue_name: &QueueKey) -> bool {
        let queue = match self.queues.get(queue_name) {
            Some(q) => q,
            None => return false,
        };

        if queue.config.schedule.is_empty() {
            return true; // No schedule = always open
        }

        let tz: chrono_tz::Tz = match queue.config.timezone.parse() {
            Ok(tz) => tz,
            Err(_) => {
                warn!(queue = %queue_name, tz = %queue.config.timezone, "Invalid timezone, treating as always open");
                return true;
            }
        };

        let now = chrono::Utc::now().with_timezone(&tz);
        let current_day = now.weekday().num_days_from_monday() as u8; // 0=Mon..6=Sun
        let current_time = now.format("%H:%M").to_string();

        for entry in &queue.config.schedule {
            if entry.days.contains(&current_day)
                && current_time >= entry.start_time
                && current_time < entry.end_time
            {
                return true;
            }
        }

        false
    }

    /// Transfer a call from one queue to another (queue chaining).
    /// Returns the new position in the target queue.
    pub async fn transfer_to_queue(
        &self,
        call_id: &str,
        from_queue: &QueueKey,
        to_queue: &QueueKey,
    ) -> Result<usize> {
        // Remove from source queue
        let mut call = {
            let mut source = self
                .queues
                .get_mut(from_queue)
                .ok_or_else(|| anyhow::anyhow!("Source queue '{}' not found", from_queue))?;
            source.remove_call(call_id).ok_or_else(|| {
                anyhow::anyhow!("Call '{}' not found in queue '{}'", call_id, from_queue)
            })?
        };

        // Reset for new queue
        call.attempts = 0;
        if to_queue.tenant_id != call.tenant_id {
            bail!("Target queue '{}' not found", to_queue);
        }
        call.queue_name = to_queue.name.clone();

        let tenant_id = call.tenant_id;

        // Insert into target queue
        let mut target = self
            .queues
            .get_mut(to_queue)
            .ok_or_else(|| anyhow::anyhow!("Target queue '{}' not found", to_queue))?;

        if target.waiting_calls.len() >= target.config.max_queue_depth {
            bail!(
                "Target queue '{}' is full ({}/{})",
                to_queue,
                target.waiting_calls.len(),
                target.config.max_queue_depth
            );
        }

        target.insert_call(call);
        let position = target.waiting_calls.len();
        drop(target);

        info!(
            call_id = %call_id,
            from = %from_queue,
            to = %to_queue,
            position = position,
            "Call transferred between queues"
        );

        events::caller_transferred(
            &self.events,
            &from_queue.name,
            &to_queue.name,
            call_id,
            &tenant_id,
        )
        .await;

        Ok(position)
    }

    /// Get the closed destination for a queue (closed_destination or overflow_destination).
    pub fn get_closed_destination(&self, queue_name: &QueueKey) -> Option<String> {
        self.queues.get(queue_name).and_then(|q| {
            q.config
                .closed_destination
                .clone()
                .or_else(|| q.config.overflow_destination.clone())
        })
    }

    // ---- Drain Operations ----

    /// Start draining a queue — reject new calls, let existing ones finish.
    pub async fn drain_queue(&self, queue_name: &QueueKey) -> Result<()> {
        let tenant_id = {
            let mut queue = self
                .queues
                .get_mut(queue_name)
                .ok_or_else(|| anyhow::anyhow!("Queue '{}' not found", queue_name))?;
            queue.draining = true;
            queue.tenant_id
        };
        events::queue_draining(&self.events, &queue_name.name, &tenant_id).await;
        info!(queue = %queue_name, "Queue draining started");
        Ok(())
    }

    /// Stop draining — resume accepting calls.
    pub async fn undrain_queue(&self, queue_name: &QueueKey) -> Result<()> {
        let mut queue = self
            .queues
            .get_mut(queue_name)
            .ok_or_else(|| anyhow::anyhow!("Queue '{}' not found", queue_name))?;
        queue.draining = false;
        drop(queue);
        info!(queue = %queue_name, "Queue draining cancelled");
        Ok(())
    }

    /// Check if a queue is draining.
    pub fn is_queue_draining(&self, queue_name: &QueueKey) -> bool {
        self.queues
            .get(queue_name)
            .map(|q| q.draining)
            .unwrap_or(false)
    }

    // ---- Config Reload ----

    /// Reload queue configuration. Adds new queues, updates existing ones.
    /// Does NOT delete queues that are removed from config (to avoid dropping active calls).
    /// Returns list of newly added queue names (for spawning distribution loops).
    pub fn reload_config(
        &self,
        new_config: QueueSystemConfig,
        default_tenant_id: TenantId,
    ) -> Vec<QueueKey> {
        let definitions = new_config
            .queues
            .iter()
            .map(|(name, config)| TenantQueueDefinition {
                name: name.clone(),
                tenant_id: default_tenant_id,
                config: config.clone(),
            })
            .collect::<Vec<_>>();

        self.sync_queue_definitions(definitions, new_config)
            .unwrap_or_else(|e| {
                warn!(error = %e, "Failed to reload queue configuration");
                Vec::new()
            })
    }

    /// Synchronize the runtime queue set to the desired definitions.
    ///
    /// - Existing queues are updated in-place to preserve waiting callers.
    /// - New queues are inserted and returned so callers can spawn loops.
    /// - Removed queues stop accepting new calls immediately by dropping their
    ///   extension mapping. They are deleted only when no callers remain.
    pub fn sync_queue_definitions(
        &self,
        definitions: Vec<TenantQueueDefinition>,
        system_config: QueueSystemConfig,
    ) -> Result<Vec<QueueKey>> {
        let mut new_queues = Vec::new();
        let mut desired = HashSet::new();
        let mut seen_extensions = HashSet::new();

        for definition in &definitions {
            if !desired.insert(definition.key()) {
                bail!(
                    "Duplicate queue name '{}' for tenant '{}' in runtime configuration",
                    definition.name,
                    definition.tenant_id
                );
            }

            let extension_key = (definition.tenant_id, definition.config.extension.clone());
            if !seen_extensions.insert(extension_key) {
                bail!(
                    "Duplicate queue extension '{}' for tenant '{}'",
                    definition.config.extension,
                    definition.tenant_id
                );
            }
        }

        for definition in &definitions {
            let key = definition.key();
            if let Some(mut queue) = self.queues.get_mut(&key) {
                let old_extension = queue.config.extension.clone();
                if old_extension != definition.config.extension {
                    self.extension_map
                        .remove(&(key.tenant_id, old_extension.clone()));
                    self.extension_map.insert(
                        (key.tenant_id, definition.config.extension.clone()),
                        key.clone(),
                    );
                }
                queue.config = definition.config.clone();
                queue.draining = false;
            } else {
                self.queues.insert(
                    key.clone(),
                    Queue::new(
                        definition.name.clone(),
                        definition.tenant_id,
                        definition.config.clone(),
                    ),
                );
                self.extension_map.insert(
                    (key.tenant_id, definition.config.extension.clone()),
                    key.clone(),
                );
                self.calls_handled_today.insert(key.clone(), 0);
                self.calls_abandoned_today.insert(key.clone(), 0);
                self.calls_within_sl.insert(key.clone(), 0);
                self.calls_offered_today.insert(key.clone(), 0);
                self.round_robin_counters
                    .insert(key.clone(), AtomicUsize::new(0));
                new_queues.push(key);
            }
        }

        let existing = self
            .queues
            .iter()
            .map(|entry| entry.key().clone())
            .collect::<Vec<_>>();
        for key in existing {
            if desired.contains(&key) {
                continue;
            }

            if let Some(queue) = self.queues.get(&key) {
                self.extension_map
                    .remove(&(queue.tenant_id, queue.config.extension.clone()));

                if queue.waiting_calls.is_empty() {
                    drop(queue);
                    self.forget_queue(&key);
                } else if let Some(mut queue) = self.queues.get_mut(&key) {
                    queue.draining = true;
                }
            }
        }

        *self.config.write() = system_config;

        // Run on a timer as well as at start: only a change is news.
        if new_queues.is_empty() {
            debug!(
                updated = self.queues.len(),
                "Queue configuration synchronized"
            );
        } else {
            info!(
                updated = self.queues.len(),
                new = new_queues.len(),
                "Queue configuration synchronized"
            );
        }
        Ok(new_queues)
    }

    /// Drop a queue and everything kept for it.
    fn forget_queue(&self, key: &QueueKey) {
        self.queues.remove(key);
        self.round_robin_counters.remove(key);
        self.calls_handled_today.remove(key);
        self.calls_abandoned_today.remove(key);
        self.calls_within_sl.remove(key);
        self.calls_offered_today.remove(key);
        self.sla_warned.remove(key);
        self.stats_history.remove(key);
        self.campaign_numbers.remove(key);
        self.campaign_active_dials.remove(key);
        self.campaign_stats.remove(key);
        self.campaign_running.remove(key);
    }

    // ---- Agent Operations ----

    /// Log an agent into one or more of its tenant's queues, named.
    pub async fn agent_login(
        &self,
        agent_id: &AgentKey,
        extension: &str,
        queues: &[String],
        skills: Vec<String>,
    ) -> Result<()> {
        let tenant_id = agent_id.tenant_id;
        // Validate that all requested queues exist
        for q in queues {
            if !self
                .queues
                .contains_key(&QueueKey::new(tenant_id, q.clone()))
            {
                bail!("Queue '{}' does not exist", q);
            }
        }

        let mut agent = Agent::new(agent_id.id.clone(), extension.to_string(), tenant_id);
        agent.queues = queues.to_vec();
        agent.skills = skills;
        agent.state = AgentState::Available;
        agent.state_changed_at = Instant::now();
        agent.logged_in_at = Some(Instant::now());
        agent.max_concurrent_calls = self.config.read().default_max_concurrent_calls;

        // Populate per-queue priority overrides from queue configs
        for q_name in queues {
            if let Some(queue) = self.queues.get(&QueueKey::new(tenant_id, q_name.clone())) {
                if let Some(&prio) = queue.config.agent_priorities.get(&agent_id.id) {
                    agent.queue_priorities.insert(q_name.clone(), prio);
                }
            }
        }

        self.agents.insert(agent_id.clone(), agent);

        info!(agent_id = %agent_id, queues = ?queues, "Agent logged in");

        for q in queues {
            events::agent_logged_in(&self.events, q, &agent_id.id, &tenant_id).await;
        }

        self.persist_agent_change(&tenant_id);

        Ok(())
    }

    /// Log an agent out of all queues.
    pub async fn agent_logout(&self, agent_id: &AgentKey) -> Result<()> {
        let mut agent = self
            .agents
            .get_mut(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent '{}' not found", agent_id))?;

        let old_state = agent.state.to_string();
        agent.state = AgentState::LoggedOut;
        agent.state_changed_at = Instant::now();
        let tenant_id = agent.tenant_id;
        let agent_queues = agent.queues.clone();
        drop(agent);

        info!(agent_id = %agent_id, "Agent logged out");

        for q in &agent_queues {
            events::agent_logged_out(&self.events, q, &agent_id.id, &tenant_id).await;
        }
        events::agent_state_changed(
            &self.events,
            &agent_id.id,
            &old_state,
            "logged_out",
            None,
            &tenant_id,
        )
        .await;

        self.persist_agent_change(&tenant_id);

        Ok(())
    }

    /// Set an agent's state (e.g., Available, Away).
    pub async fn set_agent_state(&self, agent_id: &AgentKey, state: AgentState) -> Result<()> {
        let mut agent = self
            .agents
            .get_mut(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent '{}' not found", agent_id))?;

        let old_state = agent.state.to_string();
        let new_state = state.to_string();
        agent.state = state;
        agent.state_changed_at = Instant::now();
        // Reset consecutive no-answer counter and clear pause reason when manually set to Available
        if state == AgentState::Available {
            agent.consecutive_no_answers = 0;
            agent.pause_reason = None;
        }
        let tenant_id = agent.tenant_id;
        drop(agent);

        debug!(agent_id = %agent_id, old_state = %old_state, new_state = %new_state, "Agent state changed");

        events::agent_state_changed(
            &self.events,
            &agent_id.id,
            &old_state,
            &new_state,
            None,
            &tenant_id,
        )
        .await;

        self.persist_agent_change(&tenant_id);

        Ok(())
    }

    /// Asynchronously persist all agent state for a tenant.
    /// Spawns a detached task so the caller is not blocked.
    fn persist_agent_change(&self, tenant_id: &TenantId) {
        if let Some(ref store) = self.queue_store {
            let store = Arc::clone(store);
            let tid = *tenant_id;
            let agents: Vec<StoredAgent> = self
                .agents
                .iter()
                .filter(|a| a.tenant_id == tid)
                .map(|a| StoredAgent {
                    id: a.id.clone(),
                    extension: a.extension.clone(),
                    queues: a.queues.clone(),
                    skills: a.skills.clone(),
                    priority: a.priority,
                    state: a.state.to_string(),
                    queue_priorities: a.queue_priorities.clone(),
                    max_concurrent_calls: a.max_concurrent_calls,
                })
                .collect();
            tokio::spawn(async move {
                if let Err(e) = store.save_agents(&tid, agents).await {
                    warn!(error = %e, "Failed to persist agent state");
                }
            });
        }
    }

    /// Mark an agent's call as completed. Transitions OnCall → WrapUp and
    /// schedules automatic transition to Available after the wrap-up timeout.
    /// If the agent still has other active calls, stays OnCall.
    pub fn agent_call_completed(&self, agent_id: &AgentKey) {
        let wrap_up_secs = self.config.read().wrap_up_time_secs;

        if let Some(mut agent) = self.agents.get_mut(agent_id) {
            agent.current_calls = agent.current_calls.saturating_sub(1);
            agent.calls_handled += 1;
            agent.last_call_ended = Some(Instant::now());

            // Only transition to WrapUp when no more active calls
            if agent.current_calls == 0 {
                // Track talk time before transitioning
                let on_call_duration = agent.state_changed_at.elapsed().as_secs();
                agent.total_talk_time_secs += on_call_duration;

                agent.state = AgentState::WrapUp;
                agent.state_changed_at = Instant::now();
                agent.wrap_up_extensions_used = 0;
                drop(agent);

                // Cancel any existing wrap-up timer
                if let Some((_, old_token)) = self.wrap_up_cancels.remove(agent_id) {
                    old_token.cancel();
                }

                // Create new cancellation token and spawn timer
                let token = CancellationToken::new();
                self.wrap_up_cancels.insert(agent_id.clone(), token.clone());
                self.spawn_wrap_up_timer(agent_id, wrap_up_secs, token);
            } else {
                drop(agent);
                debug!(agent_id = %agent_id, "Call completed but agent still has active calls");
            }
        } else {
            warn!(agent_id = %agent_id, "agent_call_completed: agent not found");
        }
    }

    /// Spawn a wrap-up timer task that transitions the agent to Available
    /// after the given duration, unless cancelled via the token.
    fn spawn_wrap_up_timer(&self, agent_id: &AgentKey, secs: u32, token: CancellationToken) {
        let agents = Arc::clone(&self.agents);
        let events = self.events.clone();
        let wrap_up_cancels = Arc::clone(&self.wrap_up_cancels);
        let agent_id = agent_id.clone();

        tokio::spawn(async move {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(secs as u64)) => {
                    if let Some(mut agent) = agents.get_mut(&agent_id) {
                        if agent.state == AgentState::WrapUp {
                            agent.total_wrap_up_time_secs += agent.state_changed_at.elapsed().as_secs();
                            agent.state = AgentState::Available;
                            agent.state_changed_at = Instant::now();
                            let tenant_id = agent.tenant_id;
                            drop(agent);
                            debug!(agent_id = %agent_id, "Wrap-up complete, agent now available");
                            events::agent_state_changed(
                                &events, &agent_id.id, "wrap_up", "available", None, &tenant_id,
                            ).await;
                        }
                    }
                    wrap_up_cancels.remove(&agent_id);
                }
                _ = token.cancelled() => {
                    debug!(agent_id = %agent_id, "Wrap-up timer cancelled");
                }
            }
        });
    }

    /// Extend an agent's wrap-up timer. Returns the number of extensions used.
    ///
    /// Split into sync + async to keep parking_lot guards out of the async
    /// state machine (parking_lot guards are `!Send`).
    pub async fn extend_wrap_up(&self, agent_id: &AgentKey) -> Result<u32> {
        let (extensions_used, tenant_id) = self.extend_wrap_up_sync(agent_id)?;

        events::agent_state_changed(
            &self.events,
            &agent_id.id,
            "wrap_up",
            "wrap_up",
            Some("wrap_up_extended"),
            &tenant_id,
        )
        .await;

        Ok(extensions_used)
    }

    /// Synchronous portion of extend_wrap_up — validates, cancels old timer,
    /// spawns new timer, returns (extensions_used, tenant_id).
    fn extend_wrap_up_sync(&self, agent_id: &AgentKey) -> Result<(u32, TenantId)> {
        let config = self.config.read();
        let extension_secs = config.wrap_up_extension_secs;
        let max_extensions = config.max_wrap_up_extensions;
        drop(config);

        let mut agent = self
            .agents
            .get_mut(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent '{}' not found", agent_id))?;

        if agent.state != AgentState::WrapUp {
            bail!(
                "Agent '{}' is not in wrap-up (state: {})",
                agent_id,
                agent.state
            );
        }

        if agent.wrap_up_extensions_used >= max_extensions {
            bail!(
                "Agent '{}' has reached maximum wrap-up extensions ({}/{})",
                agent_id,
                agent.wrap_up_extensions_used,
                max_extensions
            );
        }

        agent.wrap_up_extensions_used += 1;
        let extensions_used = agent.wrap_up_extensions_used;
        let tenant_id = agent.tenant_id;
        drop(agent);

        // Cancel the old wrap-up timer
        if let Some((_, old_token)) = self.wrap_up_cancels.remove(agent_id) {
            old_token.cancel();
        }

        // Create new cancellation token and spawn a new timer
        let token = CancellationToken::new();
        self.wrap_up_cancels.insert(agent_id.clone(), token.clone());
        self.spawn_wrap_up_timer(agent_id, extension_secs, token);

        info!(
            agent_id = %agent_id,
            extensions_used = extensions_used,
            max = max_extensions,
            extension_secs = extension_secs,
            "Wrap-up timer extended"
        );

        Ok((extensions_used, tenant_id))
    }

    // ---- Campaign / Predictive Dialer ----

    /// Load a list of numbers into the campaign dial queue.
    pub fn load_campaign_numbers(&self, queue_name: &QueueKey, numbers: Vec<CampaignNumber>) {
        let count = numbers.len();
        self.campaign_numbers
            .insert(queue_name.clone(), VecDeque::from(numbers));
        // Initialize or reset stats
        let mut stats = self
            .campaign_stats
            .entry(queue_name.clone())
            .or_insert_with(CampaignStats::default);
        stats.numbers_remaining = count;
        stats.active_dials = 0;
        stats.calls_answered = 0;
        stats.calls_no_answer = 0;
        stats.calls_busy = 0;
        stats.calls_failed = 0;
        stats.calls_abandoned = 0;
        info!(queue = %queue_name, numbers = count, "Campaign numbers loaded");
    }

    /// Pop the next number to dial from the campaign queue.
    pub fn next_campaign_number(&self, queue_name: &QueueKey) -> Option<CampaignNumber> {
        let mut entry = self.campaign_numbers.get_mut(queue_name)?;
        let number = entry.pop_front()?;
        // Update remaining count in stats
        if let Some(mut stats) = self.campaign_stats.get_mut(queue_name) {
            stats.numbers_remaining = entry.len();
        }
        Some(number)
    }

    /// Record the outcome of a campaign call.
    pub fn campaign_call_result(
        &self,
        queue_name: &QueueKey,
        destination: &str,
        outcome: CampaignCallOutcome,
    ) {
        // Remove from active dials
        if let Some(mut active) = self.campaign_active_dials.get_mut(queue_name) {
            active.remove(destination);
        }
        // Update stats
        if let Some(mut stats) = self.campaign_stats.get_mut(queue_name) {
            if let Some(active) = self.campaign_active_dials.get(queue_name) {
                stats.active_dials = active.len();
            }
            match outcome {
                CampaignCallOutcome::Answered => stats.calls_answered += 1,
                CampaignCallOutcome::NoAnswer => stats.calls_no_answer += 1,
                CampaignCallOutcome::Busy => stats.calls_busy += 1,
                CampaignCallOutcome::Failed => stats.calls_failed += 1,
                CampaignCallOutcome::Abandoned => stats.calls_abandoned += 1,
            }
        }
    }

    /// Start the campaign for a queue.
    pub fn set_campaign_running(&self, queue_name: &QueueKey, running: bool) {
        self.campaign_running.insert(queue_name.clone(), running);
        if let Some(mut stats) = self.campaign_stats.get_mut(queue_name) {
            stats.running = running;
        }
        if running {
            info!(queue = %queue_name, "Campaign started");
        } else {
            info!(queue = %queue_name, "Campaign stopped");
        }
    }

    /// Check if a campaign is currently running for a queue.
    pub fn is_campaign_running(&self, queue_name: &QueueKey) -> bool {
        self.campaign_running
            .get(queue_name)
            .map(|v| *v)
            .unwrap_or(false)
    }

    /// Get campaign statistics for a queue.
    pub fn campaign_stats(&self, queue_name: &QueueKey) -> Option<CampaignStats> {
        self.campaign_stats.get(queue_name).map(|s| s.clone())
    }

    /// Count available agents for a given queue.
    pub fn count_available_agents(&self, queue_name: &QueueKey) -> usize {
        self.agents
            .iter()
            .filter(|entry| {
                let agent = entry.value();
                agent.is_in(queue_name) && agent.is_available()
            })
            .count()
    }

    /// Get the number of active campaign dials for a queue.
    pub fn campaign_active_dial_count(&self, queue_name: &QueueKey) -> usize {
        self.campaign_active_dials
            .get(queue_name)
            .map(|s| s.len())
            .unwrap_or(0)
    }

    /// Register a destination as an active campaign dial.
    pub fn add_campaign_active_dial(&self, queue_name: &QueueKey, destination: &str) {
        let mut entry = self
            .campaign_active_dials
            .entry(queue_name.clone())
            .or_insert_with(HashSet::new);
        entry.insert(destination.to_string());
        if let Some(mut stats) = self.campaign_stats.get_mut(queue_name) {
            stats.active_dials = entry.len();
        }
    }

    // ---- Call Lifecycle ----

    /// Add a call to a queue. Returns the caller's position (1-based).
    pub async fn enqueue_call(&self, call: QueuedCall) -> Result<usize> {
        let queue_name = call.queue_key();
        let call_id = call.call_id.clone();
        let caller_uri = call.caller_uri.clone();
        let tenant_id = call.tenant_id;

        // Check if queue is open (schedule check)
        if !self.is_queue_open(&queue_name) {
            bail!("Queue '{}' is currently closed", queue_name);
        }

        // Check if queue is draining
        if self.is_queue_draining(&queue_name) {
            bail!(
                "Queue '{}' is draining — not accepting new calls",
                queue_name
            );
        }

        let mut queue = self
            .queues
            .get_mut(&queue_name)
            .ok_or_else(|| anyhow::anyhow!("Queue '{}' does not exist", queue_name))?;

        // Check queue depth
        if queue.waiting_calls.len() >= queue.config.max_queue_depth {
            bail!(
                "Queue '{}' is full ({}/{})",
                queue_name,
                queue.waiting_calls.len(),
                queue.config.max_queue_depth
            );
        }

        queue.insert_call(call);
        let position = queue.waiting_calls.len(); // Position of last inserted
        drop(queue);

        // Update stats
        if let Some(mut count) = self.calls_offered_today.get_mut(&queue_name) {
            *count += 1;
        }

        info!(
            queue = %queue_name,
            call_id = %call_id,
            position = position,
            "Call enqueued"
        );

        events::caller_enqueued(
            &self.events,
            &queue_name.name,
            &call_id,
            &caller_uri,
            position,
            &tenant_id,
        )
        .await;

        Ok(position)
    }

    /// Remove a call from its queue (e.g., when agent answers).
    /// Returns the dequeued call if found.
    pub fn dequeue_call(&self, call_id: &str) -> Option<QueuedCall> {
        // Search all queues for this call
        for mut queue in self.queues.iter_mut() {
            if let Some(call) = queue.remove_call(call_id) {
                debug!(queue = %queue.name, call_id = %call_id, "Call dequeued");
                return Some(call);
            }
        }
        None
    }

    /// Handle a caller abandoning the queue (hung up while waiting).
    pub async fn caller_abandoned(&self, call_id: &str) {
        for mut queue in self.queues.iter_mut() {
            if let Some(call) = queue.remove_call(call_id) {
                let wait_time = call.enqueued_at.elapsed().as_secs();
                let queue_name = queue.key().clone();
                drop(queue);

                info!(
                    queue = %queue_name,
                    call_id = %call_id,
                    wait_time_secs = wait_time,
                    "Caller abandoned queue"
                );

                if let Some(mut count) = self.calls_abandoned_today.get_mut(&queue_name) {
                    *count += 1;
                }

                events::caller_abandoned(
                    &self.events,
                    &queue_name.name,
                    call_id,
                    wait_time,
                    call.position,
                    &call.tenant_id,
                )
                .await;

                return;
            }
        }
    }

    // ---- Distribution ----

    /// Check if any higher-priority queue (lower priority number) has waiting calls
    /// that this agent could serve. If so, defer — let that queue's loop claim them.
    pub fn should_defer_agent(&self, agent_id: &AgentKey, queue_name: &QueueKey) -> bool {
        let this_queue_priority = self
            .queues
            .get(queue_name)
            .map(|q| q.config.priority)
            .unwrap_or(u32::MAX);

        let agent = match self.agents.get(agent_id) {
            Some(a) => a,
            None => return false,
        };

        for other_queue_name in agent.queue_keys() {
            if other_queue_name == *queue_name {
                continue;
            }
            if let Some(other_queue) = self.queues.get(&other_queue_name) {
                // Skip queues that are lower or equal priority (higher or equal number)
                if other_queue.config.priority >= this_queue_priority {
                    continue;
                }
                // Higher-priority queue has waiting calls — defer this agent
                if !other_queue.waiting_calls.is_empty() {
                    return true;
                }
            }
        }
        false
    }

    /// Select the next agent for a call in the given queue.
    /// Returns None if no agents are available for that queue.
    pub fn select_agent(&self, queue_name: &QueueKey) -> Option<DistributionPlan> {
        let queue = self.queues.get(queue_name)?;
        let strategy = queue.config.strategy;
        let required_skills = queue.config.required_skills.clone();
        let agent_weights = queue.config.agent_weights.clone();
        let ring_timeout = self.config.read().max_ring_time_secs;
        drop(queue);

        let mut available_agents: Vec<Agent> = Vec::new();
        for entry in self.agents.iter() {
            let agent = entry.value();
            if agent.is_available() && agent.is_in(queue_name) {
                available_agents.push(agent.clone());
            }
        }

        // Filter out agents that should be deferred to higher-priority queues
        available_agents.retain(|agent| !self.should_defer_agent(&agent.key(), queue_name));

        // Filter out agents in DND/Busy via presence checker
        if let Some(ref checker) = *self.presence_checker.read() {
            let before = available_agents.len();
            available_agents.retain(|agent| !checker.is_dnd(&agent.tenant_id, &agent.extension));
            let filtered = before - available_agents.len();
            if filtered > 0 {
                debug!(
                    queue = %queue_name,
                    filtered_count = filtered,
                    remaining = available_agents.len(),
                    "Agents filtered by presence DND state"
                );
            }
        }

        // Sort by per-queue priority (lower = higher priority), then by ID for deterministic order
        available_agents.sort_by(|a, b| {
            let a_prio = a
                .queue_priorities
                .get(&queue_name.name)
                .copied()
                .unwrap_or(a.priority);
            let b_prio = b
                .queue_priorities
                .get(&queue_name.name)
                .copied()
                .unwrap_or(b.priority);
            a_prio.cmp(&b_prio).then(a.id.cmp(&b.id))
        });

        let refs: Vec<&Agent> = available_agents.iter().collect();

        let rr_index = self
            .round_robin_counters
            .get(queue_name)
            .map(|c| c.load(Ordering::Relaxed))
            .unwrap_or(0);

        let (plan, new_rr) = distribution::select_agent_weighted(
            strategy,
            &refs,
            rr_index,
            ring_timeout,
            &required_skills,
            &agent_weights,
        )?;

        // Update round-robin counter
        if let Some(counter) = self.round_robin_counters.get(queue_name) {
            counter.store(new_rr, Ordering::Relaxed);
        }

        Some(plan)
    }

    /// Mark an agent as ringing (transitional state — still considered "available"
    /// for tracking but won't be selected again until this attempt resolves).
    pub async fn mark_agent_ringing(&self, agent_id: &AgentKey, _call_id: &str) {
        if let Some(mut agent) = self.agents.get_mut(agent_id) {
            agent.current_calls += 1;
            if agent.state != AgentState::OnCall {
                agent.state = AgentState::OnCall;
                agent.state_changed_at = Instant::now();
            }
        }
    }

    /// Agent answered a queued call.
    pub async fn agent_answered(&self, agent_id: &AgentKey, call_id: &str) {
        if let Some(mut agent) = self.agents.get_mut(agent_id) {
            agent.state = AgentState::OnCall;
            agent.state_changed_at = Instant::now();
            agent.consecutive_no_answers = 0;
            let tenant_id = agent.tenant_id;
            drop(agent);

            // Find and remove the call from its queue
            if let Some(call) = self.dequeue_call(call_id) {
                let wait_time = call.enqueued_at.elapsed().as_secs();
                let queue_name = call.queue_key();

                // Update stats
                if let Some(mut count) = self.calls_handled_today.get_mut(&queue_name) {
                    *count += 1;
                }

                let sl_threshold = self.config.read().service_level_threshold_secs as u64;
                if wait_time <= sl_threshold {
                    if let Some(mut count) = self.calls_within_sl.get_mut(&queue_name) {
                        *count += 1;
                    }
                }

                info!(
                    queue = %queue_name,
                    agent_id = %agent_id,
                    call_id = %call_id,
                    wait_time_secs = wait_time,
                    "Agent answered queued call"
                );

                events::caller_dequeued(
                    &self.events,
                    &queue_name.name,
                    call_id,
                    &agent_id.id,
                    wait_time,
                    &tenant_id,
                )
                .await;
            }
        }
    }

    /// Agent's ring was cancelled because the caller hung up.
    /// Marks agent available again (if no other calls) and removes the call from the queue.
    pub async fn agent_no_answer_for_cancel(&self, agent_id: &AgentKey, call_id: &str) {
        if let Some(mut agent) = self.agents.get_mut(agent_id) {
            agent.current_calls = agent.current_calls.saturating_sub(1);
            if agent.current_calls == 0 {
                agent.state = AgentState::Available;
                agent.state_changed_at = Instant::now();
            }
        }
        // Remove call from queue if still there
        self.dequeue_call(call_id);
    }

    /// Agent didn't answer — return call to queue or overflow.
    pub async fn agent_no_answer(&self, agent_id: &AgentKey, call_id: &str) {
        let max_no_answer = self.config.read().max_no_answer;

        // Update agent state: decrement call count, increment no-answer counter
        if let Some(mut agent) = self.agents.get_mut(agent_id) {
            agent.current_calls = agent.current_calls.saturating_sub(1);
            agent.consecutive_no_answers += 1;
            if max_no_answer > 0 && agent.consecutive_no_answers >= max_no_answer {
                let old_state = agent.state.to_string();
                agent.state = AgentState::Away;
                agent.state_changed_at = Instant::now();
                agent.pause_reason = Some("auto_away_no_answer".to_string());
                let tenant_id = agent.tenant_id;
                drop(agent);
                warn!(
                    agent_id = %agent_id,
                    consecutive_no_answers = max_no_answer,
                    "Agent auto-set to Away after max consecutive no-answers"
                );
                events::agent_state_changed(
                    &self.events,
                    &agent_id.id,
                    &old_state,
                    "away",
                    Some("auto_away_no_answer"),
                    &tenant_id,
                )
                .await;
                self.persist_agent_change(&tenant_id);
            } else if agent.current_calls == 0 {
                agent.state = AgentState::Available;
                agent.state_changed_at = Instant::now();
                drop(agent);
            } else {
                drop(agent);
            }
        }

        // The call should still be in the queue (not dequeued yet for no-answer).
        // Increment its attempt counter.
        for mut queue in self.queues.iter_mut() {
            if let Some(call) = queue
                .waiting_calls
                .iter_mut()
                .find(|c| c.call_id == call_id)
            {
                call.attempts += 1;
                let queue_name = queue.key().clone();
                let retry = queue.config.retry_on_no_answer;
                drop(queue);

                if retry {
                    debug!(
                        queue = %queue_name,
                        call_id = %call_id,
                        agent_id = %agent_id,
                        "Agent no-answer, call stays in queue for retry"
                    );
                } else {
                    // Remove and overflow
                    if let Some(mut q) = self.queues.get_mut(&queue_name) {
                        if let Some(removed) = q.remove_call(call_id) {
                            let dest = q.config.overflow_destination.clone().unwrap_or_default();
                            drop(q);

                            warn!(
                                queue = %queue_name,
                                call_id = %call_id,
                                "Agent no-answer and retry disabled, overflowing"
                            );

                            events::caller_overflowed(
                                &self.events,
                                &queue_name.name,
                                call_id,
                                &dest,
                                "no_answer_no_retry",
                                &removed.tenant_id,
                            )
                            .await;
                        }
                    }
                }
                return;
            }
        }
    }

    // ---- Pause / Kick ----

    /// Pause an agent with optional auto-resume duration and reason.
    pub async fn pause_agent(
        &self,
        agent_id: &AgentKey,
        duration_secs: Option<u32>,
        reason: Option<String>,
    ) -> Result<()> {
        let mut agent = self
            .agents
            .get_mut(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent '{}' not found", agent_id))?;

        let old_state = agent.state.to_string();
        agent.state = AgentState::Paused;
        agent.state_changed_at = Instant::now();
        agent.pause_reason = reason.clone();

        let effective_duration = duration_secs.or_else(|| {
            let d = self.config.read().auto_pause_resume_secs;
            if d > 0 {
                Some(d)
            } else {
                None
            }
        });

        if let Some(secs) = effective_duration {
            agent.pause_resume_at = Some(Instant::now() + Duration::from_secs(secs as u64));
        } else {
            agent.pause_resume_at = None;
        }

        let tenant_id = agent.tenant_id;
        drop(agent);

        info!(agent_id = %agent_id, duration_secs = ?effective_duration, "Agent paused");

        events::agent_state_changed(
            &self.events,
            &agent_id.id,
            &old_state,
            "paused",
            reason.as_deref(),
            &tenant_id,
        )
        .await;
        self.persist_agent_change(&tenant_id);

        // Spawn auto-resume task if duration was provided
        if let Some(secs) = effective_duration {
            let agents = Arc::clone(&self.agents);
            let events = self.events.clone();
            let agent_id_owned = agent_id.clone();
            let tid = tenant_id;
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(secs as u64)).await;
                if let Some(mut agent) = agents.get_mut(&agent_id_owned) {
                    if agent.state == AgentState::Paused {
                        agent.state = AgentState::Available;
                        agent.state_changed_at = Instant::now();
                        agent.pause_resume_at = None;
                        agent.pause_reason = None;
                        drop(agent);
                        debug!(agent_id = %agent_id_owned, "Pause auto-resumed, agent now available");
                        events::agent_state_changed(
                            &events,
                            &agent_id_owned.id,
                            "paused",
                            "available",
                            None,
                            &tid,
                        )
                        .await;
                    }
                }
            });
        }

        Ok(())
    }

    /// Unpause an agent, returning them to Available.
    pub async fn unpause_agent(&self, agent_id: &AgentKey) -> Result<()> {
        let mut agent = self
            .agents
            .get_mut(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent '{}' not found", agent_id))?;

        if agent.state != AgentState::Paused {
            bail!(
                "Agent '{}' is not paused (state: {})",
                agent_id,
                agent.state
            );
        }

        agent.state = AgentState::Available;
        agent.state_changed_at = Instant::now();
        agent.pause_resume_at = None;
        agent.pause_reason = None;
        agent.consecutive_no_answers = 0;
        let tenant_id = agent.tenant_id;
        drop(agent);

        info!(agent_id = %agent_id, "Agent unpaused");

        events::agent_state_changed(
            &self.events,
            &agent_id.id,
            "paused",
            "available",
            None,
            &tenant_id,
        )
        .await;
        self.persist_agent_change(&tenant_id);

        Ok(())
    }

    /// Force-logout (kick) an agent from the queue system.
    pub async fn kick_agent(&self, agent_id: &AgentKey, reason: &str) -> Result<()> {
        let mut agent = self
            .agents
            .get_mut(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent '{}' not found", agent_id))?;

        let old_state = agent.state.to_string();
        agent.state = AgentState::LoggedOut;
        agent.state_changed_at = Instant::now();
        let tenant_id = agent.tenant_id;
        let agent_queues = agent.queues.clone();
        drop(agent);

        info!(agent_id = %agent_id, reason = %reason, "Agent kicked");

        events::agent_kicked(&self.events, &agent_id.id, reason, &tenant_id).await;
        for q in &agent_queues {
            events::agent_logged_out(&self.events, q, &agent_id.id, &tenant_id).await;
        }
        events::agent_state_changed(
            &self.events,
            &agent_id.id,
            &old_state,
            "logged_out",
            Some(reason),
            &tenant_id,
        )
        .await;

        self.persist_agent_change(&tenant_id);

        Ok(())
    }

    // ---- Agent Statistics ----

    /// Get per-agent statistics.
    pub fn agent_stats(&self, agent_id: &AgentKey) -> Option<AgentStats> {
        let agent = self.agents.get(agent_id)?;
        let logged_in_duration = agent
            .logged_in_at
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(1);
        let busy_time = agent.total_talk_time_secs + agent.total_wrap_up_time_secs;
        let occupancy = if logged_in_duration > 0 {
            (busy_time as f64 / logged_in_duration as f64) * 100.0
        } else {
            0.0
        };
        Some(AgentStats {
            agent_id: agent.id.clone(),
            state: agent.state.to_string(),
            extension: agent.extension.clone(),
            queues: agent.queues.clone(),
            calls_handled: agent.calls_handled,
            consecutive_no_answers: agent.consecutive_no_answers,
            total_talk_time_secs: agent.total_talk_time_secs,
            total_wrap_up_time_secs: agent.total_wrap_up_time_secs,
            occupancy_pct: occupancy,
            time_in_current_state_secs: agent.state_changed_at.elapsed().as_secs(),
            current_calls: agent.current_calls,
            max_concurrent_calls: agent.max_concurrent_calls,
            pause_reason: agent.pause_reason.clone(),
        })
    }

    /// Get statistics for all agents.
    pub fn all_agent_stats(&self) -> Vec<AgentStats> {
        self.agents
            .iter()
            .filter_map(|entry| self.agent_stats(entry.key()))
            .collect()
    }

    /// Get statistics for all agents visible to a tenant.
    pub fn all_agent_stats_for_tenant(&self, tenant_id: &TenantId) -> Vec<AgentStats> {
        self.agents
            .iter()
            .filter(|entry| entry.value().tenant_id == *tenant_id)
            .filter_map(|entry| self.agent_stats(entry.key()))
            .collect()
    }

    // ---- Query Methods ----

    // ---- Dynamic Queue Provisioning ----

    /// Create a new queue at runtime.
    pub fn create_queue(&self, key: QueueKey, queue_config: QueueConfig) -> Result<()> {
        if self.queues.contains_key(&key) {
            bail!("Queue '{}' already exists", key);
        }
        let tenant_id = key.tenant_id;
        if self
            .extension_map
            .contains_key(&(tenant_id, queue_config.extension.clone()))
        {
            bail!(
                "Queue extension '{}' already exists in tenant '{}'",
                queue_config.extension,
                tenant_id
            );
        }
        let queue = Queue::new(key.name.clone(), tenant_id, queue_config.clone());
        self.extension_map
            .insert((tenant_id, queue_config.extension.clone()), key.clone());
        self.round_robin_counters
            .insert(key.clone(), AtomicUsize::new(0));
        self.calls_handled_today.insert(key.clone(), 0);
        self.calls_abandoned_today.insert(key.clone(), 0);
        self.calls_within_sl.insert(key.clone(), 0);
        self.calls_offered_today.insert(key.clone(), 0);
        self.queues.insert(key.clone(), queue);

        info!(queue = %key, tenant_id = %tenant_id, "Queue created dynamically");
        Ok(())
    }

    /// Update an existing queue's configuration at runtime.
    /// Preserves waiting calls and agent memberships.
    pub fn update_queue(&self, key: &QueueKey, queue_config: QueueConfig) -> Result<()> {
        let mut queue = self
            .queues
            .get_mut(key)
            .ok_or_else(|| anyhow::anyhow!("Queue '{}' not found", key))?;

        // Update extension mapping if it changed
        let old_extension = queue.config.extension.clone();
        let tenant_id = key.tenant_id;
        if old_extension != queue_config.extension {
            if let Some(existing_queue) = self
                .extension_map
                .get(&(tenant_id, queue_config.extension.clone()))
                .map(|entry| entry.clone())
            {
                if existing_queue != *key {
                    bail!(
                        "Queue extension '{}' already exists in tenant '{}'",
                        queue_config.extension,
                        tenant_id
                    );
                }
            }
            self.extension_map.remove(&(tenant_id, old_extension));
            self.extension_map
                .insert((tenant_id, queue_config.extension.clone()), key.clone());
        }

        queue.config = queue_config;
        drop(queue);

        info!(queue = %key, tenant_id = %tenant_id, "Queue configuration updated");
        Ok(())
    }

    /// Delete a queue at runtime. Fails if there are waiting calls.
    pub fn delete_queue(&self, key: &QueueKey) -> Result<()> {
        let queue = self
            .queues
            .get(key)
            .ok_or_else(|| anyhow::anyhow!("Queue '{}' not found", key))?;

        if !queue.waiting_calls.is_empty() {
            bail!(
                "Cannot delete queue '{}': {} calls still waiting",
                key,
                queue.waiting_calls.len()
            );
        }

        let extension = queue.config.extension.clone();
        drop(queue);

        self.forget_queue(key);
        self.extension_map.remove(&(key.tenant_id, extension));

        // Remove agents' membership in this queue
        for mut agent in self.agents.iter_mut() {
            if agent.tenant_id == key.tenant_id {
                agent.queues.retain(|q| *q != key.name);
            }
        }

        info!(queue = %key, tenant_id = %key.tenant_id, "Queue deleted");
        Ok(())
    }

    /// List every queue on the node, each tenant's.
    pub fn list_queues(&self) -> Vec<QueueKey> {
        self.queues
            .iter()
            .map(|entry| entry.key().clone())
            .collect()
    }

    /// List the names of a tenant's queues.
    pub fn list_queue_names_for_tenant(&self, tenant_id: &TenantId) -> Vec<String> {
        self.queues
            .iter()
            .filter(|entry| entry.key().tenant_id == *tenant_id)
            .map(|entry| entry.key().name.clone())
            .collect()
    }

    /// A tenant's queues with their configuration.
    pub fn queue_configs_for_tenant(&self, tenant_id: &TenantId) -> Vec<(String, QueueConfig)> {
        self.queues
            .iter()
            .filter(|entry| entry.key().tenant_id == *tenant_id)
            .map(|entry| (entry.key().name.clone(), entry.value().config.clone()))
            .collect()
    }

    /// Get the configuration for a specific queue.
    pub fn get_queue_config(&self, queue_name: &QueueKey) -> Option<QueueConfig> {
        self.queues.get(queue_name).map(|q| q.config.clone())
    }

    /// Get the merged overflow destinations for a queue (legacy single + list).
    pub fn get_overflow_destinations(&self, queue_name: &QueueKey) -> Vec<String> {
        self.queues
            .get(queue_name)
            .map(|q| q.config.effective_overflow_destinations())
            .unwrap_or_default()
    }

    /// List all agents that are members of a specific queue.
    pub fn list_agents_for_queue(&self, queue_name: &QueueKey) -> Vec<Agent> {
        self.agents
            .iter()
            .filter(|entry| entry.value().is_in(queue_name))
            .map(|entry| entry.value().clone())
            .collect()
    }

    /// Get a specific agent.
    pub fn get_agent(&self, agent_id: &AgentKey) -> Option<Agent> {
        self.agents.get(agent_id).map(|a| a.clone())
    }

    /// Get the number of callers waiting in a specific queue.
    pub fn get_queue_waiting_count(&self, queue_name: &QueueKey) -> usize {
        self.queues
            .get(queue_name)
            .map(|q| q.waiting_calls.len())
            .unwrap_or(0)
    }

    /// Get the system config: the node's settings and its TOML queues (the
    /// default tenant's), not the queues from the database.
    pub fn get_system_config(&self) -> QueueSystemConfig {
        self.config.read().clone()
    }

    // ---- Statistics ----

    /// Get real-time statistics for a single queue.
    pub fn queue_stats(&self, queue_name: &QueueKey) -> Option<QueueStats> {
        let queue = self.queues.get(queue_name)?;
        let now = Instant::now();

        let calls_waiting = queue.waiting_calls.len();
        let (avg_wait, longest_wait) = if calls_waiting > 0 {
            let total_wait: u64 = queue
                .waiting_calls
                .iter()
                .map(|c| now.duration_since(c.enqueued_at).as_secs())
                .sum();
            let longest = queue
                .waiting_calls
                .iter()
                .map(|c| now.duration_since(c.enqueued_at).as_secs())
                .max()
                .unwrap_or(0);
            (total_wait as f64 / calls_waiting as f64, longest)
        } else {
            (0.0, 0)
        };

        // Count agents in each state for this queue
        let mut agents_available = 0usize;
        let mut agents_on_call = 0usize;
        let mut agents_total = 0usize;

        for entry in self.agents.iter() {
            let agent = entry.value();
            if agent.is_in(queue_name) && agent.state != AgentState::LoggedOut {
                agents_total += 1;
                match agent.state {
                    AgentState::Available => agents_available += 1,
                    AgentState::OnCall => agents_on_call += 1,
                    _ => {}
                }
            }
        }

        let handled = self
            .calls_handled_today
            .get(queue_name)
            .map(|v| *v)
            .unwrap_or(0);
        let abandoned = self
            .calls_abandoned_today
            .get(queue_name)
            .map(|v| *v)
            .unwrap_or(0);
        let within_sl = self
            .calls_within_sl
            .get(queue_name)
            .map(|v| *v)
            .unwrap_or(0);
        let offered = self
            .calls_offered_today
            .get(queue_name)
            .map(|v| *v)
            .unwrap_or(0);

        let service_level_pct = if offered > 0 {
            (within_sl as f64 / offered as f64) * 100.0
        } else {
            100.0
        };

        drop(queue);

        Some(QueueStats {
            queue_name: queue_name.name.clone(),
            calls_waiting,
            agents_available,
            agents_on_call,
            agents_total,
            avg_wait_time_secs: avg_wait,
            longest_wait_secs: longest_wait,
            calls_handled_today: handled,
            calls_abandoned_today: abandoned,
            service_level_pct,
        })
    }

    /// Get statistics for all configured queues.
    pub fn all_queue_stats(&self) -> Vec<QueueStats> {
        self.queues
            .iter()
            .filter_map(|entry| self.queue_stats(entry.key()))
            .collect()
    }

    /// Get statistics for all queues visible to a tenant.
    pub fn all_queue_stats_for_tenant(&self, tenant_id: &TenantId) -> Vec<QueueStats> {
        self.queues
            .iter()
            .filter(|entry| entry.value().tenant_id == *tenant_id)
            .filter_map(|entry| self.queue_stats(entry.key()))
            .collect()
    }

    /// Estimate wait time in seconds for a caller based on their queue position,
    /// average handle time of agents, and number of available agents.
    /// Returns None if the caller is not found or no data is available.
    pub fn estimate_wait_secs(&self, call_id: &str) -> Option<u64> {
        // Find the caller's queue and position
        let (queue_name, position) = {
            let mut found = None;
            for queue in self.queues.iter() {
                if let Some(call) = queue.waiting_calls.iter().find(|c| c.call_id == call_id) {
                    found = Some((queue.key().clone(), call.position));
                    break;
                }
            }
            found?
        };

        // Count available agents and compute average handle time for this queue
        let mut agents_available = 0u64;
        let mut total_handle_time = 0u64;
        let mut total_calls = 0u64;

        for entry in self.agents.iter() {
            let agent = entry.value();
            if agent.is_in(&queue_name) && agent.state != AgentState::LoggedOut {
                if agent.state == AgentState::Available {
                    agents_available += 1;
                }
                total_handle_time += agent.total_talk_time_secs;
                total_calls += agent.calls_handled;
            }
        }

        if agents_available == 0 || total_calls == 0 {
            return None;
        }

        // Average handle time per call
        let avg_handle = total_handle_time as f64 / total_calls as f64;
        // Add wrap-up time
        let wrap_up = self.config.read().wrap_up_time_secs as f64;
        let avg_cycle = avg_handle + wrap_up;

        // ETA = position * avg_cycle / agents_available
        let eta = (position as f64 * avg_cycle) / agents_available as f64;
        Some(eta.ceil() as u64)
    }

    /// Get the current position of a caller in any queue.
    /// Returns the 1-based position, or None if the call is not found.
    pub fn get_caller_position(&self, call_id: &str) -> Option<usize> {
        for queue in self.queues.iter() {
            if let Some(call) = queue.waiting_calls.iter().find(|c| c.call_id == call_id) {
                return Some(call.position);
            }
        }
        None
    }

    /// Check SLA thresholds for a tenant's queues and emit warnings for any below threshold.
    pub async fn check_sla_warnings(&self, tenant_id: &TenantId) {
        let queues = self
            .queues
            .iter()
            .filter(|queue| queue.tenant_id == *tenant_id)
            .map(|queue| queue.key().clone())
            .collect::<Vec<_>>();
        for key in queues {
            let Some(queue) = self.queues.get(&key) else {
                continue;
            };
            let threshold = queue.config.sla_warning_threshold_pct;
            if threshold <= 0.0 {
                // Warned, then the warning turned off: over.
                if self.sla_warned.remove(&key).is_some() {
                    drop(queue);
                    events::service_level_recovered(
                        &self.events,
                        &key.name,
                        0.0,
                        threshold,
                        0,
                        0,
                        tenant_id,
                    )
                    .await;
                }
                continue;
            }
            let queue_name = queue.key().clone();
            drop(queue);

            let offered = self
                .calls_offered_today
                .get(&queue_name)
                .map(|v| *v)
                .unwrap_or(0);
            let within_sl = self
                .calls_within_sl
                .get(&queue_name)
                .map(|v| *v)
                .unwrap_or(0);

            if offered == 0 {
                continue; // No calls yet, skip
            }

            let current_pct = (within_sl as f64 / offered as f64) * 100.0;
            if current_pct >= threshold {
                if self.sla_warned.remove(&queue_name).is_some() {
                    info!(
                        queue = %queue_name,
                        current_pct = %format!("{:.1}", current_pct),
                        "Service level back at its warning threshold"
                    );
                    events::service_level_recovered(
                        &self.events,
                        &queue_name.name,
                        current_pct,
                        threshold,
                        offered,
                        within_sl,
                        tenant_id,
                    )
                    .await;
                }
            } else {
                self.sla_warned.insert(queue_name.clone());
                warn!(
                    queue = %queue_name,
                    current_pct = %format!("{:.1}", current_pct),
                    threshold_pct = %format!("{:.1}", threshold),
                    "Service level below warning threshold"
                );
                events::service_level_warning(
                    &self.events,
                    &queue_name.name,
                    current_pct,
                    threshold,
                    offered,
                    within_sl,
                    tenant_id,
                )
                .await;
            }
        }
    }

    /// Record stats snapshots to the in-memory ring buffer (and persistent store if available).
    async fn record_stats_snapshots(&self, stats: &[QueueStats], tenant_id: &TenantId) {
        let now_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        for s in stats {
            let snapshot = StoredQueueSnapshot {
                queue_name: s.queue_name.clone(),
                timestamp_epoch: now_epoch,
                calls_waiting: s.calls_waiting,
                agents_available: s.agents_available,
                agents_on_call: s.agents_on_call,
                agents_total: s.agents_total,
                avg_wait_time_secs: s.avg_wait_time_secs,
                longest_wait_secs: s.longest_wait_secs,
                calls_handled_today: s.calls_handled_today,
                calls_abandoned_today: s.calls_abandoned_today,
                service_level_pct: s.service_level_pct,
            };

            // Save to in-memory ring buffer (max 1440 entries = 24h at 1-min intervals)
            let mut buffer = self
                .stats_history
                .entry(QueueKey::new(*tenant_id, s.queue_name.clone()))
                .or_insert_with(VecDeque::new);
            if buffer.len() >= 1440 {
                buffer.pop_front();
            }
            buffer.push_back(snapshot.clone());
            drop(buffer);

            // Persist to storage if available
            if let Some(ref store) = self.queue_store {
                let store = Arc::clone(store);
                let tid = *tenant_id;
                tokio::spawn(async move {
                    if let Err(e) = store.save_stats_snapshot(&tid, snapshot).await {
                        warn!(error = %e, "Failed to persist stats snapshot");
                    }
                });
            }
        }
    }

    /// Query historical stats snapshots from in-memory buffer.
    /// Returns snapshots filtered by time range, ordered by timestamp ascending.
    pub fn query_stats_history(
        &self,
        queue_name: &QueueKey,
        from_epoch: Option<u64>,
        to_epoch: Option<u64>,
        limit: usize,
    ) -> Vec<StoredQueueSnapshot> {
        if let Some(buffer) = self.stats_history.get(queue_name) {
            buffer
                .iter()
                .filter(|s| from_epoch.is_none_or(|from| s.timestamp_epoch >= from))
                .filter(|s| to_epoch.is_none_or(|to| s.timestamp_epoch <= to))
                .take(limit)
                .cloned()
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Spawn a periodic task that publishes queue stats snapshots to the
    /// event bus, every `stats_publish_interval_secs` of the system config as
    /// it is at each tick; none while it is 0.
    pub fn start_stats_publisher(
        self: &Arc<Self>,
        tenant_id: TenantId,
    ) -> tokio::task::JoinHandle<()> {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let every = this.config.read().stats_publish_interval_secs;
                if every == 0 {
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    continue;
                }
                tokio::time::sleep(std::time::Duration::from_secs(every)).await;
                // Off, this node publishes nothing for queues it does not
                // run (`docs/LIVE_SETTINGS.md` L2).
                if !this.is_enabled() {
                    continue;
                }
                // Each tenant's queues as that tenant's, the TOML's tenant
                // even with none.
                let mut tenants = this
                    .queues
                    .iter()
                    .map(|queue| queue.tenant_id)
                    .collect::<HashSet<_>>();
                tenants.insert(tenant_id);
                for tenant in tenants {
                    let stats = this.all_queue_stats_for_tenant(&tenant);
                    if !stats.is_empty() {
                        events::stats_snapshot(&this.events, stats.clone(), &tenant).await;
                        this.record_stats_snapshots(&stats, &tenant).await;
                    }
                    this.check_sla_warnings(&tenant).await;
                }
            }
        })
    }

    /// Reset all daily statistics counters to zero (UTC midnight reset).
    pub fn reset_daily_stats(&self) {
        for mut entry in self.calls_handled_today.iter_mut() {
            *entry = 0;
        }
        for mut entry in self.calls_abandoned_today.iter_mut() {
            *entry = 0;
        }
        for mut entry in self.calls_within_sl.iter_mut() {
            *entry = 0;
        }
        for mut entry in self.calls_offered_today.iter_mut() {
            *entry = 0;
        }
        info!("Daily queue stats reset");
    }

    /// Spawn a background task that resets daily stats at UTC midnight.
    pub fn start_daily_reset(self: &Arc<Self>) -> JoinHandle<()> {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let now = std::time::SystemTime::now();
                let since_epoch = now.duration_since(std::time::UNIX_EPOCH).unwrap();
                let secs_today = since_epoch.as_secs() % 86400;
                let secs_until_midnight = 86400 - secs_today;
                tokio::time::sleep(Duration::from_secs(secs_until_midnight)).await;
                this.reset_daily_stats();
            }
        })
    }

    /// Look up a queued call by its SIP Call-ID without removing it.
    pub fn get_queued_call(&self, call_id: &str) -> Option<QueuedCall> {
        for queue in self.queues.iter() {
            if let Some(call) = queue.waiting_calls.iter().find(|c| c.call_id == call_id) {
                return Some(call.clone());
            }
        }
        None
    }

    /// Mark a queued call as a callback request. The call stays in the queue
    /// but will be handled as an outbound callback when an agent becomes available.
    pub fn mark_callback(&self, call_id: &str, callback_uri: &str) -> bool {
        for mut queue in self.queues.iter_mut() {
            if let Some(call) = queue
                .waiting_calls
                .iter_mut()
                .find(|c| c.call_id == call_id)
            {
                call.is_callback = true;
                call.callback_uri = Some(callback_uri.to_string());
                return true;
            }
        }
        false
    }

    /// Get all callback calls in a specific queue.
    /// Returns a list of (call_id, callback_uri) pairs.
    pub fn get_callback_calls(&self, queue_name: &QueueKey) -> Vec<(String, String)> {
        if let Some(queue) = self.queues.get(queue_name) {
            queue
                .waiting_calls
                .iter()
                .filter(|c| c.is_callback)
                .filter_map(|c| {
                    c.callback_uri
                        .as_ref()
                        .map(|uri| (c.call_id.clone(), uri.clone()))
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Get callback calls that are ready to be attempted (cooldown expired).
    /// Filters by: is_callback, has callback_uri, and last_callback_attempt
    /// is either None or older than the queue's callback_retry_delay_secs.
    /// Returns (call_id, callback_uri) pairs.
    pub fn get_ready_callbacks(&self, queue_name: &QueueKey) -> Vec<(String, String)> {
        if let Some(queue) = self.queues.get(queue_name) {
            let delay = Duration::from_secs(queue.config.callback_retry_delay_secs as u64);
            queue
                .waiting_calls
                .iter()
                .filter(|c| c.is_callback && c.callback_uri.is_some())
                .filter(|c| match c.last_callback_attempt {
                    None => true,
                    Some(last) => last.elapsed() >= delay,
                })
                .filter_map(|c| {
                    c.callback_uri
                        .as_ref()
                        .map(|uri| (c.call_id.clone(), uri.clone()))
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Increment the callback attempt counter for a call and set last_callback_attempt.
    /// Returns the new attempt count, or None if call not found.
    pub fn increment_callback_attempts(&self, call_id: &str) -> Option<u32> {
        for mut queue in self.queues.iter_mut() {
            if let Some(call) = queue
                .waiting_calls
                .iter_mut()
                .find(|c| c.call_id == call_id)
            {
                call.callback_attempts += 1;
                call.last_callback_attempt = Some(Instant::now());
                return Some(call.callback_attempts);
            }
        }
        None
    }

    /// Cancel a pending callback by removing it from the queue.
    /// Returns true if the callback was found and removed.
    pub fn cancel_callback(&self, call_id: &str) -> bool {
        for mut queue in self.queues.iter_mut() {
            if let Some(idx) = queue
                .waiting_calls
                .iter()
                .position(|c| c.call_id == call_id && c.is_callback)
            {
                queue.waiting_calls.remove(idx);
                queue.recompute_positions();
                info!(call_id = %call_id, queue = %queue.name, "Callback cancelled");
                return true;
            }
        }
        false
    }

    /// List all pending callbacks across all queues for the REST API.
    pub fn list_all_callbacks(&self) -> Vec<crate::types::CallbackInfo> {
        let now = Instant::now();
        let mut result = Vec::new();
        for queue in self.queues.iter() {
            for call in &queue.waiting_calls {
                if call.is_callback {
                    if let Some(ref uri) = call.callback_uri {
                        result.push(crate::types::CallbackInfo {
                            tenant_id: call.tenant_id,
                            call_id: call.call_id.clone(),
                            queue_name: queue.name.clone(),
                            callback_uri: uri.clone(),
                            caller_display: call.caller_display.clone(),
                            attempts: call.callback_attempts,
                            enqueued_at_secs_ago: now.duration_since(call.enqueued_at).as_secs(),
                            last_attempt_secs_ago: call
                                .last_callback_attempt
                                .map(|t| now.duration_since(t).as_secs()),
                        });
                    }
                }
            }
        }
        result
    }

    /// Remove callbacks that have exceeded callback_max_attempts.
    /// Returns removed calls for event publishing.
    pub fn remove_expired_callbacks(&self, queue_name: &QueueKey) -> Vec<QueuedCall> {
        let mut expired = Vec::new();
        if let Some(mut queue) = self.queues.get_mut(queue_name) {
            let max_attempts = queue.config.callback_max_attempts;
            if max_attempts == 0 {
                return expired; // Unlimited attempts
            }
            let mut i = 0;
            while i < queue.waiting_calls.len() {
                if queue.waiting_calls[i].is_callback
                    && queue.waiting_calls[i].callback_attempts >= max_attempts
                {
                    let call = queue.waiting_calls.remove(i);
                    info!(
                        call_id = %call.call_id,
                        queue = %queue_name,
                        attempts = call.callback_attempts,
                        max = max_attempts,
                        "Callback expired after max attempts"
                    );
                    expired.push(call);
                } else {
                    i += 1;
                }
            }
            if !expired.is_empty() {
                queue.recompute_positions();
            }
        }
        expired
    }

    /// Handle callback recipient failure (no-answer/reject/timeout).
    /// Unlike agent_no_answer(), this does NOT penalize the agent's no-answer counter.
    /// Instead, it makes the agent available again and increments callback attempts.
    pub async fn agent_callback_recipient_failed(&self, agent_id: &AgentKey, call_id: &str) {
        // Make agent available without penalizing
        if let Some(mut agent) = self.agents.get_mut(agent_id) {
            agent.current_calls = agent.current_calls.saturating_sub(1);
            if agent.current_calls == 0 {
                agent.state = AgentState::Available;
                agent.state_changed_at = Instant::now();
            }
        }

        // Increment callback attempt counter
        self.increment_callback_attempts(call_id);
    }

    /// Restore agent state from persistent storage after a service restart.
    /// Returns the number of agents restored.
    pub async fn restore_agents(
        &self,
        store: &dyn QueueStore,
        tenant_id: &TenantId,
    ) -> Result<usize> {
        let stored = store.load_agents(tenant_id).await?;
        let count = stored.len();

        for sa in stored {
            // Only restore agents whose queues still exist in config
            let valid_queues: Vec<String> = sa
                .queues
                .iter()
                .filter(|q| {
                    self.queues
                        .contains_key(&QueueKey::new(*tenant_id, (*q).clone()))
                })
                .cloned()
                .collect();

            if valid_queues.is_empty() {
                debug!(agent_id = %sa.id, "Skipping agent restore: no valid queues");
                continue;
            }

            let state = match sa.state.as_str() {
                "available" => AgentState::Available,
                "away" => AgentState::Away,
                "paused" => AgentState::Paused,
                _ => {
                    debug!(agent_id = %sa.id, state = %sa.state, "Skipping agent with non-active state");
                    continue;
                }
            };

            let mut agent = Agent::new(sa.id.clone(), sa.extension.clone(), *tenant_id);
            agent.queues = valid_queues;
            agent.skills = sa.skills;
            agent.priority = sa.priority;
            agent.queue_priorities = sa.queue_priorities;
            agent.state = state;
            agent.state_changed_at = Instant::now();
            agent.logged_in_at = Some(Instant::now());
            agent.max_concurrent_calls = sa.max_concurrent_calls;

            info!(agent_id = %sa.id, "Restored agent from storage");
            self.agents.insert(agent.key(), agent);
        }

        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DistributionStrategy, QueueConfig, QueueSystemConfig};
    use std::collections::HashMap;

    fn test_tenant() -> TenantId {
        TenantId::from_uuid(uuid::Uuid::from_u128(1))
    }

    fn q(name: &str) -> QueueKey {
        QueueKey::new(test_tenant(), name)
    }

    fn a(id: &str) -> AgentKey {
        AgentKey::new(test_tenant(), id)
    }

    fn test_config() -> QueueSystemConfig {
        let mut queues = HashMap::new();
        queues.insert(
            "sales".to_string(),
            QueueConfig {
                name: "Sales".to_string(),
                extension: "6000".to_string(),
                strategy: DistributionStrategy::RoundRobin,
                max_wait_time_secs: 300,
                max_queue_depth: 5,
                overflow_destination: Some("voicemail:6000".to_string()),
                overflow_destinations: Vec::new(),
                moh_class: None,
                announce_position: true,
                announce_interval_secs: 30,
                announce_eta: false,
                retry_on_no_answer: true,
                agents: vec!["100".to_string(), "101".to_string()],
                agent_group_id: None,
                priority: 0,
                required_skills: Vec::new(),
                agent_skills: HashMap::new(),
                dtmf_exit_options: HashMap::new(),
                callback_enabled: false,
                callback_digit: None,
                agent_priorities: HashMap::new(),
                agent_weights: HashMap::new(),
                priority_escalation_secs: 0,
                schedule: Vec::new(),
                closed_destination: None,
                timezone: "UTC".to_string(),
                entry_prompt: None,
                connect_prompt: None,
                record_calls: false,
                recording_format: "wav".to_string(),
                callback_max_attempts: 3,
                callback_retry_delay_secs: 60,
                sla_warning_threshold_pct: 0.0,
                announcement_language: None,
                campaign_enabled: false,
                campaign_dial_ratio: 1.0,
                campaign_abandon_timeout_secs: 30,
            },
        );
        QueueSystemConfig {
            enabled: true,
            queues,
            wrap_up_time_secs: 5,
            service_level_threshold_secs: 20,
            max_ring_time_secs: 20,
            queue_audio_dir: None,
            stats_publish_interval_secs: 5,
            store_sync_secs: 30,
            auto_pause_resume_secs: 0,
            max_no_answer: 3,
            default_max_concurrent_calls: 1,
            recording_dir: None,
            webhook_url: None,
            wrap_up_extension_secs: 30,
            max_wrap_up_extensions: 3,
        }
    }

    fn test_queued_call(call_id: &str, queue_name: &str) -> QueuedCall {
        QueuedCall {
            id: uuid::Uuid::new_v4().to_string(),
            call_id: call_id.to_string(),
            queue_name: queue_name.to_string(),
            tenant_id: test_tenant(),
            caller_uri: "sip:caller@example.com".to_string(),
            caller_display: Some("Test Caller".to_string()),
            priority: 0,
            enqueued_at: Instant::now(),
            position: 0,
            attempts: 0,
            is_callback: false,
            callback_uri: None,
            original_priority: 0,
            callback_attempts: 0,
            last_callback_attempt: None,
        }
    }

    #[test]
    fn test_queue_manager_creation() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        assert!(manager.is_enabled());
        assert_eq!(
            manager.get_queue_for_extension_in_tenant(&test_tenant(), "6000"),
            Some(q("sales"))
        );
        assert_eq!(
            manager.get_queue_for_extension_in_tenant(&test_tenant(), "9999"),
            None
        );
        assert_eq!(
            manager.get_queue_for_extension_in_tenant(&TenantId::new(), "6000"),
            None
        );
    }

    #[tokio::test]
    async fn test_agent_login_logout() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        // Login
        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        // Verify agent is available
        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.agents_available, 1);
        assert_eq!(stats.agents_total, 1);

        // Logout
        manager.agent_logout(&a("100")).await.unwrap();
        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.agents_available, 0);
        assert_eq!(stats.agents_total, 0);
    }

    #[tokio::test]
    async fn test_agent_login_invalid_queue() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        let result = manager
            .agent_login(&a("100"), "100", &["nonexistent".to_string()], Vec::new())
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_enqueue_dequeue() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        let call = test_queued_call("call-1", "sales");
        let pos = manager.enqueue_call(call).await.unwrap();
        assert_eq!(pos, 1);

        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.calls_waiting, 1);

        let dequeued = manager.dequeue_call("call-1");
        assert!(dequeued.is_some());
        assert_eq!(dequeued.unwrap().call_id, "call-1");

        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.calls_waiting, 0);
    }

    #[tokio::test]
    async fn test_queue_full() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        // Fill the queue (max_queue_depth = 5)
        for i in 0..5 {
            let call = test_queued_call(&format!("call-{}", i), "sales");
            manager.enqueue_call(call).await.unwrap();
        }

        // 6th call should fail
        let call = test_queued_call("call-overflow", "sales");
        let result = manager.enqueue_call(call).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_select_agent_round_robin() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();
        manager
            .agent_login(&a("101"), "101", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        let plan1 = manager.select_agent(&q("sales")).unwrap();
        assert_eq!(plan1.agent_id.id, "100");

        let plan2 = manager.select_agent(&q("sales")).unwrap();
        assert_eq!(plan2.agent_id.id, "101");

        let plan3 = manager.select_agent(&q("sales")).unwrap();
        assert_eq!(plan3.agent_id.id, "100");
    }

    #[tokio::test]
    async fn test_select_agent_none_available() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        // No agents logged in
        let plan = manager.select_agent(&q("sales"));
        assert!(plan.is_none());
    }

    #[tokio::test]
    async fn test_caller_abandoned() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        let call = test_queued_call("call-1", "sales");
        manager.enqueue_call(call).await.unwrap();

        manager.caller_abandoned("call-1").await;

        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.calls_waiting, 0);
        assert_eq!(stats.calls_abandoned_today, 1);
    }

    #[tokio::test]
    async fn test_agent_answered_updates_stats() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        let call = test_queued_call("call-1", "sales");
        manager.enqueue_call(call).await.unwrap();

        manager.agent_answered(&a("100"), "call-1").await;

        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.calls_waiting, 0);
        assert_eq!(stats.calls_handled_today, 1);
        assert_eq!(stats.agents_on_call, 1);
    }

    #[test]
    fn test_all_queue_stats() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        let all_stats = manager.all_queue_stats();
        assert_eq!(all_stats.len(), 1);
        assert_eq!(all_stats[0].queue_name, "sales");
    }

    #[tokio::test]
    async fn test_set_agent_state() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        manager
            .set_agent_state(&a("100"), AgentState::Away)
            .await
            .unwrap();

        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.agents_available, 0);
        assert_eq!(stats.agents_total, 1);

        // Agent marked away should not be selected
        let plan = manager.select_agent(&q("sales"));
        assert!(plan.is_none());
    }

    /// Helper: test config with two queues for transfer tests.
    fn test_config_two_queues() -> QueueSystemConfig {
        let mut config = test_config();
        config.queues.insert(
            "support".to_string(),
            QueueConfig {
                name: "Support".to_string(),
                extension: "6001".to_string(),
                strategy: DistributionStrategy::RoundRobin,
                max_wait_time_secs: 300,
                max_queue_depth: 3,
                overflow_destination: None,
                overflow_destinations: Vec::new(),
                moh_class: None,
                announce_position: false,
                announce_interval_secs: 30,
                announce_eta: false,
                retry_on_no_answer: true,
                agents: vec!["200".to_string()],
                agent_group_id: None,
                priority: 0,
                required_skills: Vec::new(),
                agent_skills: HashMap::new(),
                dtmf_exit_options: HashMap::new(),
                callback_enabled: false,
                callback_digit: None,
                agent_priorities: HashMap::new(),
                agent_weights: HashMap::new(),
                priority_escalation_secs: 0,
                schedule: Vec::new(),
                closed_destination: None,
                timezone: "UTC".to_string(),
                entry_prompt: None,
                connect_prompt: None,
                record_calls: false,
                recording_format: "wav".to_string(),
                callback_max_attempts: 3,
                callback_retry_delay_secs: 60,
                sla_warning_threshold_pct: 0.0,
                announcement_language: None,
                campaign_enabled: false,
                campaign_dial_ratio: 1.0,
                campaign_abandon_timeout_secs: 30,
            },
        );
        config
    }

    // ---- Campaign state machine tests ----

    #[test]
    fn test_campaign_lifecycle() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        // Load numbers
        let numbers = vec![
            CampaignNumber {
                destination: "15551001".to_string(),
                caller_id: None,
                metadata: None,
            },
            CampaignNumber {
                destination: "15551002".to_string(),
                caller_id: None,
                metadata: None,
            },
            CampaignNumber {
                destination: "15551003".to_string(),
                caller_id: None,
                metadata: None,
            },
        ];
        manager.load_campaign_numbers(&q("sales"), numbers);

        // Verify stats initialized
        let stats = manager.campaign_stats(&q("sales")).unwrap();
        assert_eq!(stats.numbers_remaining, 3);
        assert!(!stats.running);

        // Start campaign
        manager.set_campaign_running(&q("sales"), true);
        assert!(manager.is_campaign_running(&q("sales")));

        // Pop a number
        let n = manager.next_campaign_number(&q("sales")).unwrap();
        assert_eq!(n.destination, "15551001");
        let stats = manager.campaign_stats(&q("sales")).unwrap();
        assert_eq!(stats.numbers_remaining, 2);

        // Record result
        manager.add_campaign_active_dial(&q("sales"), &n.destination);
        manager.campaign_call_result(&q("sales"), &n.destination, CampaignCallOutcome::Answered);
        let stats = manager.campaign_stats(&q("sales")).unwrap();
        assert_eq!(stats.calls_answered, 1);

        // Stop campaign
        manager.set_campaign_running(&q("sales"), false);
        assert!(!manager.is_campaign_running(&q("sales")));
    }

    #[test]
    fn test_campaign_stats_tracking() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        let numbers = vec![
            CampaignNumber {
                destination: "1".to_string(),
                caller_id: None,
                metadata: None,
            },
            CampaignNumber {
                destination: "2".to_string(),
                caller_id: None,
                metadata: None,
            },
            CampaignNumber {
                destination: "3".to_string(),
                caller_id: None,
                metadata: None,
            },
            CampaignNumber {
                destination: "4".to_string(),
                caller_id: None,
                metadata: None,
            },
            CampaignNumber {
                destination: "5".to_string(),
                caller_id: None,
                metadata: None,
            },
        ];
        manager.load_campaign_numbers(&q("sales"), numbers);
        manager.set_campaign_running(&q("sales"), true);

        // Pop all and record various outcomes
        for i in 1..=5 {
            let n = manager.next_campaign_number(&q("sales")).unwrap();
            manager.add_campaign_active_dial(&q("sales"), &n.destination);
            let outcome = match i {
                1 => CampaignCallOutcome::Answered,
                2 => CampaignCallOutcome::NoAnswer,
                3 => CampaignCallOutcome::Busy,
                4 => CampaignCallOutcome::Failed,
                5 => CampaignCallOutcome::Abandoned,
                _ => unreachable!(),
            };
            manager.campaign_call_result(&q("sales"), &n.destination, outcome);
        }

        let stats = manager.campaign_stats(&q("sales")).unwrap();
        assert_eq!(stats.calls_answered, 1);
        assert_eq!(stats.calls_no_answer, 1);
        assert_eq!(stats.calls_busy, 1);
        assert_eq!(stats.calls_failed, 1);
        assert_eq!(stats.calls_abandoned, 1);
        assert_eq!(stats.numbers_remaining, 0);
    }

    #[test]
    fn test_campaign_numbers_exhaustion() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        let numbers = vec![
            CampaignNumber {
                destination: "a".to_string(),
                caller_id: None,
                metadata: None,
            },
            CampaignNumber {
                destination: "b".to_string(),
                caller_id: None,
                metadata: None,
            },
        ];
        manager.load_campaign_numbers(&q("sales"), numbers);

        assert!(manager.next_campaign_number(&q("sales")).is_some());
        assert!(manager.next_campaign_number(&q("sales")).is_some());
        // Third call should return None
        assert!(manager.next_campaign_number(&q("sales")).is_none());
    }

    #[test]
    fn test_campaign_not_running_blocks_dials() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        let numbers = vec![CampaignNumber {
            destination: "x".to_string(),
            caller_id: None,
            metadata: None,
        }];
        manager.load_campaign_numbers(&q("sales"), numbers);

        // Campaign is not started — is_campaign_running should be false
        assert!(!manager.is_campaign_running(&q("sales")));
        // Numbers can still be popped (the distribution loop checks is_campaign_running)
        assert!(manager.next_campaign_number(&q("sales")).is_some());
    }

    // ---- Transfer tests ----

    #[tokio::test]
    async fn test_transfer_to_nonexistent_queue() {
        let manager = QueueManager::new(test_config_two_queues(), None, test_tenant());

        let call = test_queued_call("call-t1", "sales");
        manager.enqueue_call(call).await.unwrap();

        let result = manager
            .transfer_to_queue("call-t1", &q("sales"), &q("nonexistent"))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not found"));
    }

    #[tokio::test]
    async fn test_transfer_call_not_found() {
        let manager = QueueManager::new(test_config_two_queues(), None, test_tenant());

        let result = manager
            .transfer_to_queue("no-such-call", &q("sales"), &q("support"))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not found"));
    }

    #[tokio::test]
    async fn test_transfer_to_full_queue() {
        let manager = QueueManager::new(test_config_two_queues(), None, test_tenant());

        // Fill the support queue (max_queue_depth = 3)
        for i in 0..3 {
            let call = test_queued_call(&format!("fill-{}", i), "support");
            manager.enqueue_call(call).await.unwrap();
        }

        // Add a call to sales
        let call = test_queued_call("call-xfer", "sales");
        manager.enqueue_call(call).await.unwrap();

        // Transfer should fail because support is full
        let result = manager
            .transfer_to_queue("call-xfer", &q("sales"), &q("support"))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("full"));
    }

    // ---- Agent state machine tests ----

    #[tokio::test]
    async fn test_agent_call_completed_transitions_to_wrap_up() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        // mark_agent_ringing increments current_calls and sets OnCall
        manager.mark_agent_ringing(&a("100"), "call-1").await;
        {
            let agent = manager.agents.get(&a("100")).unwrap();
            assert_eq!(agent.state, AgentState::OnCall);
            assert_eq!(agent.current_calls, 1);
        }

        // Complete the call → WrapUp (current_calls drops to 0)
        manager.agent_call_completed(&a("100"));
        {
            let agent = manager.agents.get(&a("100")).unwrap();
            assert_eq!(agent.state, AgentState::WrapUp);
            assert_eq!(agent.current_calls, 0);
        }
    }

    #[tokio::test]
    async fn test_agent_call_completed_stays_on_call_multi() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        // Set up agent for multi-call
        {
            let mut agent = manager.agents.get_mut(&a("100")).unwrap();
            agent.max_concurrent_calls = 3;
        }

        // Simulate 2 concurrent calls via mark_agent_ringing (which increments current_calls)
        manager.mark_agent_ringing(&a("100"), "call-1").await;
        manager.mark_agent_ringing(&a("100"), "call-2").await;
        {
            let agent = manager.agents.get(&a("100")).unwrap();
            assert_eq!(agent.current_calls, 2);
            assert_eq!(agent.state, AgentState::OnCall);
        }

        // Complete 1 call — should stay OnCall since 1 call remains
        manager.agent_call_completed(&a("100"));
        {
            let agent = manager.agents.get(&a("100")).unwrap();
            assert_eq!(agent.current_calls, 1);
            assert_eq!(agent.state, AgentState::OnCall);
        }
    }

    #[tokio::test]
    async fn test_agent_call_completed_increments_calls_handled() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        manager.agent_answered(&a("100"), "call-1").await;
        manager.agent_call_completed(&a("100"));

        let agent = manager.agents.get(&a("100")).unwrap();
        assert_eq!(agent.calls_handled, 1);
        assert!(agent.last_call_ended.is_some());
    }

    #[tokio::test]
    async fn test_agent_no_answer_increments_counter() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        let call = test_queued_call("call-1", "sales");
        manager.enqueue_call(call).await.unwrap();

        manager.agent_no_answer(&a("100"), "call-1").await;

        let agent = manager.agents.get(&a("100")).unwrap();
        assert_eq!(agent.consecutive_no_answers, 1);
    }

    #[tokio::test]
    async fn test_agent_no_answer_auto_away_at_max() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        // max_no_answer = 3 in test_config
        for i in 0..3 {
            let call_id = format!("call-{}", i);
            let call = test_queued_call(&call_id, "sales");
            manager.enqueue_call(call).await.unwrap();
            manager.agent_no_answer(&a("100"), &call_id).await;
        }

        let agent = manager.agents.get(&a("100")).unwrap();
        assert_eq!(agent.state, AgentState::Away);
        assert_eq!(agent.pause_reason.as_deref(), Some("auto_away_no_answer"));
    }

    // ---- Enqueue rejection tests ----

    #[tokio::test]
    async fn test_enqueue_draining_queue_rejected() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        manager.drain_queue(&q("sales")).await.unwrap();

        let call = test_queued_call("call-1", "sales");
        let result = manager.enqueue_call(call).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("draining"));
    }

    #[tokio::test]
    async fn test_enqueue_nonexistent_queue_rejected() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        let mut call = test_queued_call("call-1", "sales");
        call.queue_name = "nonexistent".to_string();
        let result = manager.enqueue_call(call).await;
        assert!(result.is_err());
    }

    // ---- Wait estimation tests ----

    #[test]
    fn test_estimate_wait_no_agents_returns_none() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        // No agents logged in — can't estimate
        assert!(manager.estimate_wait_secs("call-1").is_none());
    }

    #[tokio::test]
    async fn test_estimate_wait_no_history_returns_none() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();

        let call = test_queued_call("call-1", "sales");
        manager.enqueue_call(call).await.unwrap();

        // Agent has 0 calls_handled → total_calls = 0 → None
        assert!(manager.estimate_wait_secs("call-1").is_none());
    }

    // ---- Queue operation tests ----

    #[tokio::test]
    async fn test_drain_undrain_queue() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        assert!(!manager.is_queue_draining(&q("sales")));

        manager.drain_queue(&q("sales")).await.unwrap();
        assert!(manager.is_queue_draining(&q("sales")));

        manager.undrain_queue(&q("sales")).await.unwrap();
        assert!(!manager.is_queue_draining(&q("sales")));
    }

    #[tokio::test]
    async fn test_caller_abandoned_removes_call_and_increments_stat() {
        let manager = QueueManager::new(test_config(), None, test_tenant());

        let call = test_queued_call("call-abandon", "sales");
        manager.enqueue_call(call).await.unwrap();
        assert_eq!(manager.queue_stats(&q("sales")).unwrap().calls_waiting, 1);

        manager.caller_abandoned("call-abandon").await;

        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.calls_waiting, 0);
        assert_eq!(stats.calls_abandoned_today, 1);
    }

    #[test]
    fn test_queue_stats_service_level_no_offered() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        // 0 offered → 100% service level
        let stats = manager.queue_stats(&q("sales")).unwrap();
        assert_eq!(stats.service_level_pct, 100.0);
    }

    /// Two tenants each with a queue called `sales` at 6000 and an agent
    /// 100 (docs/TENANT_SCOPE.md §4b): neither sees, rings or logs out the
    /// other's.
    #[tokio::test]
    async fn two_tenants_queues_and_agents_of_the_same_name_are_their_own() {
        let manager = QueueManager::new(test_config(), None, test_tenant());
        let other = TenantId::from_uuid(uuid::Uuid::from_u128(2));
        let sales = test_config().queues["sales"].clone();
        let new = manager
            .sync_queue_definitions(
                vec![
                    TenantQueueDefinition {
                        name: "sales".into(),
                        tenant_id: test_tenant(),
                        config: sales.clone(),
                    },
                    TenantQueueDefinition {
                        name: "sales".into(),
                        tenant_id: other,
                        config: sales.clone(),
                    },
                ],
                test_config(),
            )
            .unwrap();
        assert_eq!(new, vec![QueueKey::new(other, "sales")]);
        let theirs = QueueKey::new(other, "sales");
        let their_agent = AgentKey::new(other, "100");
        assert_eq!(
            manager.get_queue_for_extension_in_tenant(&other, "6000"),
            Some(theirs.clone())
        );

        manager
            .agent_login(&a("100"), "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();
        manager
            .agent_login(&their_agent, "100", &["sales".to_string()], Vec::new())
            .await
            .unwrap();
        assert_eq!(manager.queue_stats(&q("sales")).unwrap().agents_total, 1);
        assert_eq!(manager.queue_stats(&theirs).unwrap().agents_total, 1);
        assert_eq!(manager.all_agent_stats_for_tenant(&other).len(), 1);

        // A call in their queue is offered to their agent only.
        let mut call = test_queued_call("call-theirs", "sales");
        call.tenant_id = other;
        manager.enqueue_call(call).await.unwrap();
        assert_eq!(manager.queue_stats(&q("sales")).unwrap().calls_waiting, 0);
        assert_eq!(manager.get_queue_waiting_count(&theirs), 1);
        let plan = manager.select_agent(&theirs).unwrap();
        assert_eq!(plan.agent_id, their_agent);

        // Not moved into our queue of the same name.
        assert!(manager
            .transfer_to_queue("call-theirs", &theirs, &q("sales"))
            .await
            .is_err());

        // Logging ours out leaves theirs.
        manager.agent_logout(&a("100")).await.unwrap();
        assert_eq!(manager.queue_stats(&q("sales")).unwrap().agents_total, 0);
        assert_eq!(manager.queue_stats(&theirs).unwrap().agents_total, 1);

        // A tenant's agent logs in only to its own tenant's queues.
        assert!(manager
            .agent_login(
                &AgentKey::new(TenantId::new(), "100"),
                "100",
                &["sales".to_string()],
                Vec::new(),
            )
            .await
            .is_err());

        // Removing theirs (once empty) leaves ours.
        manager.dequeue_call("call-theirs");
        manager
            .sync_queue_definitions(
                vec![TenantQueueDefinition {
                    name: "sales".into(),
                    tenant_id: test_tenant(),
                    config: sales,
                }],
                test_config(),
            )
            .unwrap();
        assert!(manager.get_queue_config(&theirs).is_none());
        assert!(manager.get_queue_config(&q("sales")).is_some());
    }

    #[derive(Default)]
    struct Told(std::sync::Mutex<Vec<&'static str>>);

    #[async_trait::async_trait]
    impl EventPublisher for Told {
        async fn publish(&self, event: fcp_events::PlatformEvent) -> anyhow::Result<()> {
            self.0.lock().unwrap().push(event.event_type_name());
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_service_level_back_at_its_threshold_is_said_once() {
        let told = Arc::new(Told::default());
        let manager = QueueManager::new(test_config(), Some(told.clone()), test_tenant());
        manager
            .queues
            .get_mut(&q("sales"))
            .unwrap()
            .config
            .sla_warning_threshold_pct = 80.0;
        let set = |offered, within| {
            manager.calls_offered_today.insert(q("sales"), offered);
            manager.calls_within_sl.insert(q("sales"), within);
        };
        let tenant = test_tenant();
        // At the threshold without a warning: nothing.
        set(10, 9);
        manager.check_sla_warnings(&tenant).await;
        set(10, 5);
        manager.check_sla_warnings(&tenant).await;
        set(12, 10);
        manager.check_sla_warnings(&tenant).await;
        manager.check_sla_warnings(&tenant).await;
        assert_eq!(
            *told.0.lock().unwrap(),
            vec![
                "queue.service_level_warning",
                "queue.service_level_recovered"
            ]
        );
    }
}
