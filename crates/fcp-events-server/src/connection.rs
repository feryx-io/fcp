//! WebSocket connection management for event streaming.

use axum::extract::ws::{Message, WebSocket};
use dashmap::DashMap;
use fcp_core::TenantId;
use fcp_events::{EventFilter, PlatformEvent};
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

/// Events waiting for one WebSocket client at most: past it the client is
/// dropped (see [`ConnectionManager::publish`]).
pub const EVENTS_PER_CONNECTION: usize = 4096;

/// Unique connection identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(Uuid);

impl ConnectionId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl std::fmt::Display for ConnectionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "conn-{}", self.0)
    }
}

/// Connection metadata and state
#[derive(Debug)]
pub struct Connection {
    pub id: ConnectionId,
    pub tenant_id: TenantId,
    pub allow_all_tenants: bool,
    pub subscriptions: Vec<EventFilter>,
    pub last_activity: Instant,
    pub sender: mpsc::Sender<PlatformEvent>,
}

impl Connection {
    pub fn new(
        tenant_id: TenantId,
        allow_all_tenants: bool,
        sender: mpsc::Sender<PlatformEvent>,
    ) -> Self {
        Self {
            id: ConnectionId::new(),
            tenant_id,
            allow_all_tenants,
            subscriptions: Vec::new(),
            last_activity: Instant::now(),
            sender,
        }
    }

    /// Check if this connection is interested in an event
    pub fn matches_event(&self, event: &PlatformEvent, event_tenant: Option<&TenantId>) -> bool {
        if !self.allow_all_tenants {
            match event_tenant {
                Some(tenant_id) if tenant_id == &self.tenant_id => {}
                _ => return false,
            }
        }

        // If no subscriptions, receive all events
        if self.subscriptions.is_empty() {
            return true;
        }

        // Check if any subscription matches
        self.subscriptions
            .iter()
            .any(|filter| filter.matches(event))
    }

    /// Update activity timestamp
    pub fn touch(&mut self) {
        self.last_activity = Instant::now();
    }

    /// Check if connection has timed out
    pub fn is_timed_out(&self, timeout: Duration) -> bool {
        self.last_activity.elapsed() > timeout
    }
}

/// Connection manager for tracking all active connections
pub struct ConnectionManager {
    connections: Arc<DashMap<ConnectionId, Connection>>,
    tenant_connections: Arc<DashMap<TenantId, Vec<ConnectionId>>>,
    /// The heartbeat (for connections made from now on) and the timeout
    /// (for every connection, at the next sweep), changed while the server
    /// runs (`docs/LIVE_SETTINGS.md` L4).
    heartbeat_interval: parking_lot::RwLock<Duration>,
    client_timeout: parking_lot::RwLock<Duration>,
    /// The limits, changed while the server runs
    /// (`docs/CONFIGURATION_IN_DATABASE.md` C8): a connection made counts
    /// against the limits of the moment, and none open is closed by a
    /// lower one.
    max_connections: std::sync::atomic::AtomicUsize,
    max_connections_per_tenant: std::sync::atomic::AtomicUsize,
}

impl ConnectionManager {
    pub fn new(
        heartbeat_interval: Duration,
        client_timeout: Duration,
        max_connections: usize,
        max_connections_per_tenant: usize,
    ) -> Self {
        Self {
            connections: Arc::new(DashMap::new()),
            tenant_connections: Arc::new(DashMap::new()),
            heartbeat_interval: parking_lot::RwLock::new(heartbeat_interval),
            client_timeout: parking_lot::RwLock::new(client_timeout),
            max_connections: max_connections.into(),
            max_connections_per_tenant: max_connections_per_tenant.into(),
        }
    }

    /// Register a new connection
    pub fn register(
        &self,
        tenant_id: TenantId,
        allow_all_tenants: bool,
        sender: mpsc::Sender<PlatformEvent>,
    ) -> Result<ConnectionId, String> {
        // Check global connection limit
        use std::sync::atomic::Ordering;
        if self.connections.len() >= self.max_connections.load(Ordering::Relaxed) {
            return Err("Maximum connections reached".to_string());
        }

        // Check per-tenant connection limit
        let tenant_count = self
            .tenant_connections
            .get(&tenant_id)
            .map(|conns| conns.len())
            .unwrap_or(0);

        let per_tenant = self.max_connections_per_tenant.load(Ordering::Relaxed);
        if tenant_count >= per_tenant {
            return Err(format!(
                "Maximum connections per tenant ({}) reached",
                per_tenant
            ));
        }

        let conn = Connection::new(tenant_id, allow_all_tenants, sender);
        let conn_id = conn.id;

        info!(
            connection_id = %conn_id,
            tenant_id = %tenant_id,
            "Registering new WebSocket connection"
        );

        // Add to connections map
        self.connections.insert(conn_id, conn);

        // Add to tenant connections
        self.tenant_connections
            .entry(tenant_id)
            .or_insert_with(Vec::new)
            .push(conn_id);

        Ok(conn_id)
    }

    /// Unregister a connection
    pub fn unregister(&self, conn_id: ConnectionId) {
        if let Some((_, conn)) = self.connections.remove(&conn_id) {
            info!(
                connection_id = %conn_id,
                tenant_id = %conn.tenant_id,
                "Unregistering WebSocket connection"
            );

            // Remove from tenant connections
            if let Some(mut tenant_conns) = self.tenant_connections.get_mut(&conn.tenant_id) {
                tenant_conns.retain(|id| *id != conn_id);
            }
        }
    }

    /// Update connection subscriptions
    pub fn update_subscriptions(&self, conn_id: ConnectionId, subscriptions: Vec<EventFilter>) {
        if let Some(mut conn) = self.connections.get_mut(&conn_id) {
            debug!(
                connection_id = %conn_id,
                subscription_count = subscriptions.len(),
                "Updating connection subscriptions"
            );
            conn.subscriptions = subscriptions;
            conn.touch();
        }
    }

    /// Touch connection to update last activity
    pub fn touch(&self, conn_id: ConnectionId) {
        if let Some(mut conn) = self.connections.get_mut(&conn_id) {
            conn.touch();
        }
    }

    /// Publish event to all matching connections. A client that has let
    /// [`EVENTS_PER_CONNECTION`] events pile up unread is dropped, so a
    /// slow reader cannot grow the server's memory without end
    /// (`docs/SETTINGS_AUDIT.md` §2.7); it reconnects and reads on.
    pub fn publish(&self, event: PlatformEvent, event_tenant: Option<&TenantId>) {
        let mut send_count = 0;
        let mut error_count = 0;
        let mut too_slow = Vec::new();

        for conn_ref in self.connections.iter() {
            let conn = conn_ref.value();
            if conn.matches_event(&event, event_tenant) {
                match conn.sender.try_send(event.clone()) {
                    Ok(_) => send_count += 1,
                    Err(mpsc::error::TrySendError::Full(_)) => too_slow.push(conn.id),
                    Err(e) => {
                        error!(
                            connection_id = %conn.id,
                            error = %e,
                            "Failed to send event to connection"
                        );
                        error_count += 1;
                    }
                }
            }
        }
        for conn_id in too_slow {
            warn!(
                connection_id = %conn_id,
                queued = EVENTS_PER_CONNECTION,
                "Dropping a connection that reads too slowly"
            );
            self.unregister(conn_id);
        }

        debug!(send_count, error_count, "Published event to connections");
    }

    /// Remove timed out connections
    pub fn remove_timed_out(&self) -> usize {
        let client_timeout = *self.client_timeout.read();
        let timed_out: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|entry| entry.value().is_timed_out(client_timeout))
            .map(|entry| *entry.key())
            .collect();

        let count = timed_out.len();
        for conn_id in timed_out {
            warn!(connection_id = %conn_id, "Removing timed out connection");
            self.unregister(conn_id);
        }

        count
    }

    /// Get connection count
    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    /// Get connection count for tenant
    #[allow(dead_code)]
    pub fn tenant_connection_count(&self, tenant_id: &TenantId) -> usize {
        self.tenant_connections
            .get(tenant_id)
            .map(|conns| conns.len())
            .unwrap_or(0)
    }

    /// The limits a new connection is held to from now on.
    pub fn set_limits(&self, max_connections: usize, max_connections_per_tenant: usize) {
        use std::sync::atomic::Ordering;
        self.max_connections
            .store(max_connections, Ordering::Relaxed);
        self.max_connections_per_tenant
            .store(max_connections_per_tenant, Ordering::Relaxed);
    }

    pub fn heartbeat_interval(&self) -> Duration {
        *self.heartbeat_interval.read()
    }

    /// `[websocket] heartbeat_interval` and `client_timeout` from now on.
    pub fn set_timing(&self, heartbeat_interval: Duration, client_timeout: Duration) {
        *self.heartbeat_interval.write() = heartbeat_interval;
        *self.client_timeout.write() = client_timeout;
    }
}

/// Handle a WebSocket connection
pub async fn handle_websocket(
    socket: WebSocket,
    conn_id: ConnectionId,
    tenant_id: TenantId,
    manager: Arc<ConnectionManager>,
    mut event_rx: mpsc::Receiver<PlatformEvent>,
    batch_size: usize,
    batch_timeout: Duration,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    info!(
        connection_id = %conn_id,
        tenant_id = %tenant_id,
        "WebSocket connection established"
    );

    // Send initial connection message
    let connect_msg = serde_json::json!({
        "type": "connected",
        "connection_id": conn_id.to_string(),
        "tenant_id": tenant_id.to_string(),
    });

    if let Ok(msg) = serde_json::to_string(&connect_msg) {
        let _ = ws_tx.send(Message::Text(msg)).await;
    }

    // Heartbeat timer
    let mut heartbeat_interval = tokio::time::interval(manager.heartbeat_interval());
    heartbeat_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // Event batching
    let mut event_batch: Vec<PlatformEvent> = Vec::with_capacity(batch_size);
    let mut batch_timer = tokio::time::interval(batch_timeout);
    batch_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            // Receive WebSocket messages from client
            Some(msg_result) = ws_rx.next() => {
                match msg_result {
                    Ok(Message::Text(text)) => {
                        manager.touch(conn_id);
                        if let Err(e) = handle_client_message(&text, conn_id, &manager) {
                            error!(
                                connection_id = %conn_id,
                                error = %e,
                                "Failed to handle client message"
                            );
                        }
                    }
                    Ok(Message::Ping(data)) => {
                        manager.touch(conn_id);
                        let _ = ws_tx.send(Message::Pong(data)).await;
                    }
                    Ok(Message::Pong(_)) => {
                        manager.touch(conn_id);
                    }
                    Ok(Message::Close(_)) => {
                        info!(connection_id = %conn_id, "Client closed connection");
                        break;
                    }
                    Err(e) => {
                        error!(connection_id = %conn_id, error = %e, "WebSocket error");
                        break;
                    }
                    _ => {}
                }
            }

            // Send events to client
            Some(event) = event_rx.recv() => {
                event_batch.push(event);

                // Send batch if full
                if event_batch.len() >= batch_size {
                    if let Err(e) = send_event_batch(&mut ws_tx, &event_batch).await {
                        error!(connection_id = %conn_id, error = %e, "Failed to send event batch");
                        break;
                    }
                    event_batch.clear();
                }
            }

            // Batch timeout - send partial batch
            _ = batch_timer.tick() => {
                if !event_batch.is_empty() {
                    if let Err(e) = send_event_batch(&mut ws_tx, &event_batch).await {
                        error!(connection_id = %conn_id, error = %e, "Failed to send event batch");
                        break;
                    }
                    event_batch.clear();
                }
            }

            // Send heartbeat ping
            _ = heartbeat_interval.tick() => {
                if let Err(e) = ws_tx.send(Message::Ping(vec![])).await {
                    error!(connection_id = %conn_id, error = %e, "Failed to send heartbeat");
                    break;
                }
            }
        }
    }

    // Cleanup
    manager.unregister(conn_id);
    info!(connection_id = %conn_id, "WebSocket connection closed");
}

/// Handle client message (subscription updates, etc.)
fn handle_client_message(
    text: &str,
    conn_id: ConnectionId,
    manager: &ConnectionManager,
) -> Result<(), String> {
    let msg: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {}", e))?;

    let msg_type = msg
        .get("type")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing 'type' field".to_string())?;

    match msg_type {
        "subscribe" => {
            let filters_json = msg
                .get("filters")
                .ok_or_else(|| "Missing 'filters' field".to_string())?;

            let filters: Vec<EventFilter> = serde_json::from_value(filters_json.clone())
                .map_err(|e| format!("Invalid filters: {}", e))?;

            manager.update_subscriptions(conn_id, filters);
            Ok(())
        }
        "ping" => {
            // Just a keepalive, already touched connection
            Ok(())
        }
        _ => Err(format!("Unknown message type: {}", msg_type)),
    }
}

/// Send batch of events to client
async fn send_event_batch(
    ws_tx: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    events: &[PlatformEvent],
) -> Result<(), String> {
    let batch_msg = serde_json::json!({
        "type": "events",
        "count": events.len(),
        "events": events,
    });

    let text = serde_json::to_string(&batch_msg)
        .map_err(|e| format!("Failed to serialize events: {}", e))?;

    ws_tx
        .send(Message::Text(text))
        .await
        .map_err(|e| format!("Failed to send message: {}", e))?;

    Ok(())
}

/// Background task to cleanup timed out connections
pub async fn cleanup_task(manager: Arc<ConnectionManager>) {
    let mut interval = tokio::time::interval(Duration::from_secs(30));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        interval.tick().await;

        let removed = manager.remove_timed_out();
        if removed > 0 {
            info!(removed_count = removed, "Removed timed out connections");
        }

        debug!(
            total_connections = manager.connection_count(),
            "Connection cleanup completed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcp_events::{CallDirection, CallEvent};
    use std::time::SystemTime;

    fn initiated_event(tenant_id: TenantId) -> PlatformEvent {
        PlatformEvent::Call(CallEvent::Initiated {
            call_id: fcp_core::CallId::new(),
            tenant_id,
            from: "alice@example.com".to_string(),
            to: "bob@example.com".to_string(),
            direction: CallDirection::Inbound,
            timestamp: SystemTime::now(),
            trunk_name: None,
            trunk_id: None,
            node_id: None,
        })
    }

    #[test]
    fn test_tenant_scoped_connection_only_matches_own_tenant() {
        let (tx, _rx) = mpsc::channel(8);
        let tenant_id = TenantId::new();
        let other_tenant = TenantId::new();
        let conn = Connection::new(tenant_id, false, tx);

        let own_event = initiated_event(tenant_id);
        let other_event = initiated_event(other_tenant);

        assert!(conn.matches_event(&own_event, Some(&tenant_id)));
        assert!(!conn.matches_event(&other_event, Some(&other_tenant)));
    }

    #[test]
    fn test_admin_connection_can_match_any_tenant() {
        let (tx, _rx) = mpsc::channel(8);
        let tenant_id = TenantId::new();
        let other_tenant = TenantId::new();
        let conn = Connection::new(tenant_id, true, tx);
        let other_event = initiated_event(other_tenant);

        assert!(conn.matches_event(&other_event, Some(&other_tenant)));
    }
}
