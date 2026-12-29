//! RFC 5626 Flow Token Registry.
//!
//! This module provides a registry for mapping flow tokens to TLS/TCP connection
//! writers. Flow tokens enable connection reuse for NAT'd clients by allowing
//! the server to send requests back through the same connection the client
//! established during registration.
//!
//! # Background
//!
//! When a SIP client behind NAT registers over TLS, the server accepts the
//! inbound connection. To send requests (like INVITE) to that client, the
//! server must use the same TLS connection - opening a new connection to the
//! client's ephemeral port will fail.
//!
//! RFC 5626 defines the "Outbound" mechanism where:
//! 1. Client registers with +sip.instance and reg-id parameters
//! 2. Server generates a flow token identifying the connection
//! 3. Server stores the flow token with the registration
//! 4. When routing to the client, server uses the stored connection

use bytes::Bytes;
use dashmap::DashMap;
use std::net::SocketAddr;
use tokio::sync::mpsc;
use tracing::{debug, info};
use uuid::Uuid;

/// A flow token uniquely identifies a TLS/TCP connection.
pub type FlowToken = String;

/// What a flow over plain TCP's token starts with; a TLS flow's is
/// `flow-` and a UUID, as every flow's was before TCP had flows.
const TCP_FLOW_PREFIX: &str = "flow-tcp-";

/// Whether a flow token names a TLS connection: every token but a TCP
/// flow's. Read from the token, so it holds for a flow kept with a
/// registration or held by another node.
pub fn is_tls_flow(token: &str) -> bool {
    !token.starts_with(TCP_FLOW_PREFIX)
}

/// How much longer than the longest registration an inbound TLS or TCP
/// connection may be quiet: a phone re-registers just before its
/// registration ends.
const QUIET_MARGIN_SECS: u64 = 120;

/// How long the node's inbound TLS and TCP connections last (#627): a
/// connection quiet for longer than the longest registration granted
/// (`max_expires`) and a margin is closed, so a phone registering for an
/// hour without keepalives keeps the connection its registration names;
/// and the node pings quiet connections every `keepalive_secs` (0: never).
/// Process-wide: the idle time applies at once, pings to connections made
/// after.
pub fn set_connection_lifetime(max_expires: u32, keepalive_secs: u64) {
    sip_transport::set_established_idle_timeout(u64::from(max_expires) + QUIET_MARGIN_SECS);
    sip_transport::set_stream_keepalive_interval(keepalive_secs);
    debug!(
        idle_secs = u64::from(max_expires) + QUIET_MARGIN_SECS,
        keepalive_secs, "Inbound connection lifetime set"
    );
}

/// The TCP or TLS connection a request came in on, kept to send back down:
/// a subscription's NOTIFYs go the way its SUBSCRIBE came (RFC 5626 §5.3,
/// RFC 6665 §4.1.2.1), which is the only way to reach a phone behind NAT
/// whose Contact names a private address (#627). UDP has none.
#[derive(Clone, Debug)]
pub struct Inbound {
    /// The connection's writer.
    pub stream: mpsc::Sender<Bytes>,
    /// The address it came from.
    pub peer: SocketAddr,
}

impl Inbound {
    /// The connection a request arrived on, if it came over TCP or TLS.
    pub fn of(
        stream: Option<&mpsc::Sender<Bytes>>,
        peer: SocketAddr,
        transport: sip_transaction::TransportKind,
    ) -> Option<Self> {
        match transport {
            sip_transaction::TransportKind::Tcp | sip_transaction::TransportKind::Tls => stream
                .map(|stream| Self {
                    stream: stream.clone(),
                    peer,
                }),
            _ => None,
        }
    }

    /// Whether the connection is still open, so a request can go down it.
    pub fn is_open(&self) -> bool {
        !self.stream.is_closed()
    }
}

impl From<FlowInfo> for Inbound {
    fn from(flow: FlowInfo) -> Self {
        Self {
            stream: flow.stream,
            peer: flow.peer_addr,
        }
    }
}

/// The connections each subscription's SUBSCRIBE came on, by the
/// subscription's key: written at each SUBSCRIBE, so a refresh from a new
/// connection moves it, and read at each NOTIFY. A closed connection is let
/// go of when read, so its NOTIFYs go to the Contact as before.
#[derive(Clone, Debug, Default)]
pub struct SubscriberConnections {
    by_key: std::sync::Arc<DashMap<String, Inbound>>,
}

impl SubscriberConnections {
    /// Nothing kept yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The subscription `key`'s SUBSCRIBE came on `inbound`: kept, or
    /// forgotten when it came over UDP.
    pub fn arrived(&self, key: &str, inbound: Option<Inbound>) {
        match inbound {
            Some(inbound) => {
                self.by_key.insert(key.to_string(), inbound);
            }
            None => {
                self.by_key.remove(key);
            }
        }
        // Now and then, the subscriptions whose phone closed its connection.
        if self.by_key.len() % 64 == 0 {
            self.by_key.retain(|_, inbound| inbound.is_open());
        }
    }

    /// The open connection for subscription `key`, if there is one.
    pub fn get(&self, key: &str) -> Option<Inbound> {
        let inbound = self.by_key.get(key).map(|e| e.value().clone())?;
        if inbound.is_open() {
            Some(inbound)
        } else {
            self.by_key.remove(key);
            None
        }
    }

    /// The subscription `key` ended.
    pub fn ended(&self, key: &str) {
        self.by_key.remove(key);
    }

    /// How many are kept.
    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    /// Whether none are.
    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }
}

/// Information about a flow connection.
#[derive(Clone)]
pub struct FlowInfo {
    /// The connection writer channel for sending data.
    pub stream: mpsc::Sender<Bytes>,
    /// The peer's socket address.
    pub peer_addr: SocketAddr,
    /// Whose binding it carries, once its REGISTER succeeded: the tenant
    /// and the address of record. What another node's relay of a call down
    /// this flow is trusted for (`docs/PUSH.md` §2.4).
    pub owner: Option<(fcp_core::TenantId, String)>,
}

/// Registry for RFC 5626 flow tokens mapping to connection writers.
///
/// This enables connection reuse for NAT'd clients by storing the
/// mpsc::Sender<Bytes> that can be used to send data on the original
/// inbound connection.
#[derive(Default)]
pub struct FlowRegistry {
    /// Map from flow token to flow info (stream + peer address).
    flows: DashMap<FlowToken, FlowInfo>,
}

impl FlowRegistry {
    /// Create a new flow registry.
    pub fn new() -> Self {
        Self {
            flows: DashMap::new(),
        }
    }

    /// Register a new flow and return its token.
    ///
    /// # Arguments
    /// * `stream` - The connection writer channel for sending data
    /// * `peer_addr` - The peer's socket address
    ///
    /// # Returns
    /// A unique flow token that can be used to retrieve the connection later.
    pub fn register(&self, stream: mpsc::Sender<Bytes>, peer_addr: SocketAddr) -> FlowToken {
        self.register_tls(stream, peer_addr, true)
    }

    /// The flow for a connection: the token it already has (a phone
    /// re-registering, or calling, on the connection it registered on),
    /// else a new one. `tls` says whether the connection is TLS; a TCP
    /// flow's token says so (see [`is_tls_flow`]), so what is only offered
    /// over TLS (SDES keys) is never offered down plain TCP.
    pub fn flow_for(
        &self,
        stream: &mpsc::Sender<Bytes>,
        peer_addr: SocketAddr,
        tls: bool,
    ) -> FlowToken {
        if let Some(entry) = self
            .flows
            .iter()
            .find(|e| e.value().peer_addr == peer_addr && e.value().stream.same_channel(stream))
        {
            return entry.key().clone();
        }
        self.register_tls(stream.clone(), peer_addr, tls)
    }

    pub fn register_tls(
        &self,
        stream: mpsc::Sender<Bytes>,
        peer_addr: SocketAddr,
        tls: bool,
    ) -> FlowToken {
        let token = if tls {
            format!("flow-{}", Uuid::new_v4().simple())
        } else {
            format!("{TCP_FLOW_PREFIX}{}", Uuid::new_v4().simple())
        };
        debug!(flow_token = %token, peer = %peer_addr, "Registered new flow");
        self.flows.insert(
            token.clone(),
            FlowInfo {
                stream,
                peer_addr,
                owner: None,
            },
        );
        token
    }

    /// Look up flow info by flow token.
    ///
    /// # Arguments
    /// * `token` - The flow token to look up
    ///
    /// # Returns
    /// The flow info (stream + peer address) if found and still valid.
    pub fn lookup(&self, token: &str) -> Option<FlowInfo> {
        self.flows.get(token).map(|entry| entry.value().clone())
    }

    /// The flow carries this tenant's binding at `aor` (its REGISTER
    /// succeeded).
    pub fn set_owner(&self, token: &str, tenant: fcp_core::TenantId, aor: String) {
        if let Some(mut entry) = self.flows.get_mut(token) {
            entry.owner = Some((tenant, aor));
        }
    }

    /// Look up just the connection writer by flow token.
    pub fn lookup_stream(&self, token: &str) -> Option<mpsc::Sender<Bytes>> {
        self.flows
            .get(token)
            .map(|entry| entry.value().stream.clone())
    }

    /// Remove a flow from the registry.
    ///
    /// This should be called when the connection closes or the registration expires.
    pub fn remove(&self, token: &str) {
        if self.flows.remove(token).is_some() {
            debug!(flow_token = %token, "Removed flow from registry");
        }
    }

    /// Check if a flow token exists and the connection is still alive.
    ///
    /// This checks if the channel is closed (connection terminated).
    pub fn is_valid(&self, token: &str) -> bool {
        if let Some(entry) = self.flows.get(token) {
            // Check if the channel is still open
            !entry.value().stream.is_closed()
        } else {
            false
        }
    }

    /// Remove stale flows where the connection has closed.
    ///
    /// Returns the number of flows removed.
    pub fn cleanup_stale(&self) -> usize {
        let mut removed = 0;
        self.flows.retain(|token, flow_info| {
            if flow_info.stream.is_closed() {
                debug!(flow_token = %token, "Removing stale flow (connection closed)");
                removed += 1;
                false
            } else {
                true
            }
        });
        if removed > 0 {
            info!(removed = removed, "Cleaned up stale flows");
        }
        removed
    }

    /// Get the current number of registered flows.
    pub fn len(&self) -> usize {
        self.flows.len()
    }

    /// Check if the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.flows.is_empty()
    }

    /// Send data on a flow by token.
    ///
    /// # Arguments
    /// * `token` - The flow token
    /// * `data` - The data to send
    ///
    /// # Returns
    /// Ok(()) if the data was sent, Err if the flow doesn't exist or the connection closed.
    pub async fn send(&self, token: &str, data: Bytes) -> anyhow::Result<()> {
        let flow_info = self
            .lookup(token)
            .ok_or_else(|| anyhow::anyhow!("Flow token not found: {}", token))?;

        flow_info
            .stream
            .send(data)
            .await
            .map_err(|_| anyhow::anyhow!("Flow connection closed: {}", token))?;

        debug!(flow_token = %token, "Sent data on flow");
        Ok(())
    }
}

impl std::fmt::Debug for FlowRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlowRegistry")
            .field("flow_count", &self.flows.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_addr() -> SocketAddr {
        "192.168.1.100:5060".parse().unwrap()
    }

    #[tokio::test]
    async fn test_register_and_lookup() {
        let registry = FlowRegistry::new();
        let (tx, _rx) = mpsc::channel(10);

        let token = registry.register(tx, test_addr());
        assert!(token.starts_with("flow-"));

        // Should be able to look up the flow
        let flow_info = registry.lookup(&token);
        assert!(flow_info.is_some());
        assert_eq!(flow_info.unwrap().peer_addr, test_addr());

        // Should not find non-existent token
        assert!(registry.lookup("flow-nonexistent").is_none());
    }

    #[tokio::test]
    async fn test_remove() {
        let registry = FlowRegistry::new();
        let (tx, _rx) = mpsc::channel(10);

        let token = registry.register(tx, test_addr());
        assert_eq!(registry.len(), 1);

        registry.remove(&token);
        assert_eq!(registry.len(), 0);
        assert!(registry.lookup(&token).is_none());
    }

    #[tokio::test]
    async fn test_is_valid() {
        let registry = FlowRegistry::new();
        let (tx, rx) = mpsc::channel::<Bytes>(10);

        let token = registry.register(tx, test_addr());
        assert!(registry.is_valid(&token));

        // Drop receiver to close the channel
        drop(rx);

        // Channel is closed, should be invalid
        assert!(!registry.is_valid(&token));
    }

    #[test]
    fn a_subscription_keeps_the_open_connection_it_came_on() {
        let (tx, rx) = mpsc::channel::<Bytes>(1);
        let peer: SocketAddr = "198.51.100.7:49152".parse().unwrap();
        let connections = SubscriberConnections::new();
        assert!(Inbound::of(Some(&tx), peer, sip_transaction::TransportKind::Udp).is_none());

        connections.arrived(
            "sub-1",
            Inbound::of(Some(&tx), peer, sip_transaction::TransportKind::Tls),
        );
        assert_eq!(connections.get("sub-1").map(|i| i.peer), Some(peer));

        // A refresh over UDP forgets it.
        connections.arrived("sub-1", None);
        assert!(connections.get("sub-1").is_none());

        // A closed connection is let go of when read.
        connections.arrived(
            "sub-2",
            Inbound::of(Some(&tx), peer, sip_transaction::TransportKind::Tcp),
        );
        drop(rx);
        assert!(connections.get("sub-2").is_none());
        assert!(connections.is_empty());
    }

    #[tokio::test]
    async fn a_connection_keeps_its_flow_and_says_whether_it_is_tls() {
        let registry = FlowRegistry::new();
        let peer: SocketAddr = "192.0.2.1:5061".parse().unwrap();
        let (tls, _rx) = mpsc::channel(1);
        let first = registry.flow_for(&tls, peer, true);
        assert_eq!(
            registry.flow_for(&tls, peer, true),
            first,
            "the same connection"
        );
        assert!(is_tls_flow(&first));
        let (tcp, _rx2) = mpsc::channel(1);
        let other = registry.flow_for(&tcp, "192.0.2.1:5060".parse().unwrap(), false);
        assert_ne!(other, first, "another connection, another flow");
        assert!(!is_tls_flow(&other));
        assert!(
            is_tls_flow("flow-0123"),
            "a token from before TCP flows is TLS"
        );
        assert_eq!(registry.len(), 2);
    }

    #[tokio::test]
    async fn test_cleanup_stale() {
        let registry = FlowRegistry::new();

        // Create some flows
        let (tx1, rx1) = mpsc::channel::<Bytes>(10);
        let (tx2, _rx2) = mpsc::channel::<Bytes>(10);

        let token1 = registry.register(tx1, test_addr());
        let _token2 = registry.register(tx2, "192.168.1.101:5060".parse().unwrap());

        assert_eq!(registry.len(), 2);

        // Close first channel by dropping receiver
        drop(rx1);

        // Cleanup should remove the stale flow
        let removed = registry.cleanup_stale();
        assert_eq!(removed, 1);
        assert_eq!(registry.len(), 1);
        assert!(registry.lookup(&token1).is_none());
    }

    #[tokio::test]
    async fn test_send() {
        let registry = FlowRegistry::new();
        let (tx, mut rx) = mpsc::channel::<Bytes>(10);

        let token = registry.register(tx, test_addr());

        // Send data
        let data = Bytes::from("test data");
        registry.send(&token, data.clone()).await.unwrap();

        // Receive and verify
        let received = rx.recv().await.unwrap();
        assert_eq!(received, data);
    }

    #[tokio::test]
    async fn test_send_closed_channel() {
        let registry = FlowRegistry::new();
        let (tx, rx) = mpsc::channel::<Bytes>(10);

        let token = registry.register(tx, test_addr());
        drop(rx); // Close channel

        // Send should fail
        let result = registry.send(&token, Bytes::from("test")).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_send_nonexistent() {
        let registry = FlowRegistry::new();

        let result = registry.send("flow-nonexistent", Bytes::from("test")).await;
        assert!(result.is_err());
    }
}
