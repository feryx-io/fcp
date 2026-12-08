//! Which trunk a peer is, for what the SBC does per trunk on the wire:
//! header rules in and out, STIR/SHAKEN signing out and verification in.
//!
//! Made from the platform's trunks for the SBC, which are kept in the
//! database (`docs/CONFIGURATION_IN_DATABASE.md` C9a), and made again when
//! they change: shared through a [`Slot`] by the egress dispatchers and the
//! enforcement handler.

use crate::slot::Slot;
use fcp_sbc_core::{TrunkConfig, TrunkStirShakenConfig};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

/// Each trunk's peer addresses, and its STIR/SHAKEN modes, by name.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PeerTrunks {
    /// Peer address to trunk name (its hosts, names resolved when made).
    pub by_ip: HashMap<IpAddr, String>,
    /// Trunk name to its STIR/SHAKEN configuration.
    pub stir: HashMap<String, TrunkStirShakenConfig>,
}

impl PeerTrunks {
    /// From `trunks`. A host given by name is resolved now, blocking: call
    /// it off the runtime's workers.
    pub fn of(trunks: &[TrunkConfig]) -> Self {
        Self {
            by_ip: crate::hmr_dispatcher::build_peer_trunk_map(trunks),
            stir: trunks
                .iter()
                .map(|t| (t.name.clone(), t.stir_shaken.clone()))
                .collect(),
        }
    }

    /// The trunk at `ip`.
    pub fn trunk(&self, ip: IpAddr) -> Option<&str> {
        self.by_ip.get(&ip).map(String::as_str)
    }
}

/// The current [`PeerTrunks`], shared.
pub type PeerSlot = Slot<Arc<PeerTrunks>>;
