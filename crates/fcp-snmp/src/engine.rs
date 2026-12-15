//! A sender's SNMP engine (RFC 3411 §5): its engine ID, how many times it
//! has booted, and how long since.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::SnmpError;

/// The enterprise number every FCP OID sits under. Feryx has applied to
/// IANA for its own; until it is assigned this is 32473, which RFC 5612
/// reserves for documentation and examples (`docs/SNMP.md` §6 Q1).
pub const PEN: u32 = 32473;

/// True while [`PEN`] is the documentation placeholder.
pub const PEN_IS_PLACEHOLDER: bool = PEN == 32473;

/// An RFC 3411 engine ID in the text format: the enterprise number with
/// its top bit set, format 4, then up to 27 bytes of `text`.
pub fn engine_id_text(text: &str) -> Vec<u8> {
    let mut id = Vec::with_capacity(32);
    id.extend_from_slice(&(PEN | 0x8000_0000).to_be_bytes());
    id.push(4);
    id.extend(text.as_bytes().iter().take(27));
    if text.is_empty() {
        id.push(b'-');
    }
    id
}

/// This process's engine. `boots` rises by one each time it starts and is
/// kept on disk, as RFC 3414 §2.2 needs for a receiver to take its
/// messages after a restart; `time` is seconds since this start.
#[derive(Debug)]
pub struct LocalEngine {
    id: Vec<u8>,
    boots: u32,
    started: Instant,
}

/// The largest `snmpEngineBoots` (RFC 3414 §2.2.2): at it, the engine can
/// no longer authenticate and must be given a new id by hand.
pub const MAX_BOOTS: u32 = 2_147_483_647;

impl LocalEngine {
    /// An engine whose boots are not kept (tests, a process with nowhere
    /// to write): boots is 1.
    pub fn ephemeral(id: Vec<u8>) -> Self {
        Self {
            id,
            boots: 1,
            started: Instant::now(),
        }
    }

    /// The engine `id`, its boots read from `dir/snmp-engine-boots-<id in
    /// hex>` (one file per engine, so processes sharing a directory keep
    /// their own), one
    /// added, and written back before it is used.
    pub fn start(id: Vec<u8>, dir: &Path) -> Result<Self, SnmpError> {
        let path = boots_path(dir, &id);
        let previous = match std::fs::read_to_string(&path) {
            Ok(text) => parse_boots(&text, &id),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(SnmpError::Config(format!("{}: {e}", path.display()))),
        };
        let boots = previous.saturating_add(1).min(MAX_BOOTS);
        std::fs::create_dir_all(dir)
            .map_err(|e| SnmpError::Config(format!("{}: {e}", dir.display())))?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, format!("{} {}\n", hex::encode(&id), boots))
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| SnmpError::Config(format!("{}: {e}", path.display())))?;
        Ok(Self {
            id,
            boots,
            started: Instant::now(),
        })
    }

    pub fn id(&self) -> &[u8] {
        &self.id
    }

    pub fn boots(&self) -> u32 {
        self.boots
    }

    /// Seconds since this start (`snmpEngineTime`).
    pub fn time(&self) -> u32 {
        self.started.elapsed().as_secs().min(u64::from(MAX_BOOTS)) as u32
    }

    /// Hundredths of a second since this start, for `sysUpTime.0`.
    pub fn uptime_ticks(&self) -> u32 {
        (self.started.elapsed().as_millis() / 10 % (u128::from(u32::MAX) + 1)) as u32
    }
}

fn boots_path(dir: &Path, id: &[u8]) -> PathBuf {
    dir.join(format!("snmp-engine-boots-{}", hex::encode(id)))
}

/// The boots kept for this engine id; a file for another id counts as
/// none, since boots belong to an engine id.
fn parse_boots(text: &str, id: &[u8]) -> u32 {
    let mut parts = text.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some(kept), Some(boots)) if kept == hex::encode(id) => boots.parse().unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_id_names_the_enterprise_and_its_text() {
        let id = engine_id_text("cm-1");
        assert_eq!(&id[..4], &(PEN | 0x8000_0000).to_be_bytes());
        assert_eq!(id[4], 4);
        assert_eq!(&id[5..], b"cm-1");
        assert!(engine_id_text(&"x".repeat(40)).len() <= 32);
    }

    #[test]
    fn boots_rise_by_one_per_start_and_reset_for_a_new_id() {
        let dir = tempfile::tempdir().unwrap();
        let a = engine_id_text("a");
        assert_eq!(
            LocalEngine::start(a.clone(), dir.path()).unwrap().boots(),
            1
        );
        assert_eq!(
            LocalEngine::start(a.clone(), dir.path()).unwrap().boots(),
            2
        );
        assert_eq!(LocalEngine::start(a, dir.path()).unwrap().boots(), 3);
        // Another engine in the same directory keeps its own count.
        let b = engine_id_text("b");
        assert_eq!(
            LocalEngine::start(b.clone(), dir.path()).unwrap().boots(),
            1
        );
        assert_eq!(LocalEngine::start(b, dir.path()).unwrap().boots(), 2);
        assert_eq!(
            LocalEngine::start(engine_id_text("a"), dir.path())
                .unwrap()
                .boots(),
            4
        );
    }
}
