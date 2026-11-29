//! Sign-in security across nodes (`docs/SIGN_IN_SECURITY.md` §2): every
//! node that blocks sources keeps its table in step with Redis on its
//! service beacon's tick — the platform's limits, the blocks every node
//! made, blocks lifted by hand, and the allow and deny rules — and hands
//! the blocks it made to the stream the admin records them from.
//!
//! The keys, under the deployment's prefix:
//!
//! | Key | Type | |
//! |---|---|---|
//! | `auth_block:config` | JSON `{version, sip}` | written by the admin |
//! | `auth_block:rules` | JSON `{version, rules}` | written by the admin |
//! | `auth_block:blocked` | sorted set, source → end (unix s) | every node's blocks, when cluster-wide |
//! | `auth_block:unblocks` | sorted set, source → when (unix ms) | lifted by hand, kept a day |
//! | `auth_block:events` | stream, `block` = a [`BlockRecord`] | for the admin's history |

use fcp_core::sign_in_security::{
    unix, AuthBlockControl, BlockRecord, SipBlockSettings, SourceRule,
};
use fcp_storage_redis::RedisStorage;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::SystemTime;
use tracing::{debug, warn};

pub const CONFIG_KEY: &str = "auth_block:config";
pub const RULES_KEY: &str = "auth_block:rules";
pub const BLOCKED_KEY: &str = "auth_block:blocked";
pub const UNBLOCKS_KEY: &str = "auth_block:unblocks";
pub const EVENTS_KEY: &str = "auth_block:events";

/// Blocks kept in the stream, about.
const EVENTS_MAXLEN: usize = 10_000;
/// How long an unblock is remembered for a node that was away, in ms.
const UNBLOCK_KEEP_MS: u64 = 86_400_000;

/// The platform's settings as the admin writes them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionedSettings {
    pub version: u64,
    pub sip: SipBlockSettings,
}

/// The allow and deny rules as the admin writes them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionedRules {
    pub version: u64,
    pub rules: Vec<SourceRule>,
}

/// What one node has applied so far.
#[derive(Debug, Default)]
pub struct SyncState {
    config_version: Option<u64>,
    rules_version: Option<u64>,
    /// The latest unblock applied, unix ms.
    unblocks_seen: u64,
    /// Whether blocks are shared, from the settings last applied.
    cluster_wide: Option<bool>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// One round for node `node`: apply what the admin set, publish the blocks
/// made here, take every node's. Errors are Redis's; the table keeps what
/// it has.
pub async fn sync(
    storage: &RedisStorage,
    node: &str,
    control: &dyn AuthBlockControl,
    state: &mut SyncState,
) -> Result<(), String> {
    let mut conn = storage.connection();
    let e = |e: redis::RedisError| e.to_string();

    // The limits, when the admin has changed them.
    let config: Option<String> = redis::cmd("GET")
        .arg(storage.key(CONFIG_KEY))
        .query_async(&mut conn)
        .await
        .map_err(e)?;
    if let Some(config) = config {
        match serde_json::from_str::<VersionedSettings>(&config) {
            Ok(v) if state.config_version != Some(v.version) => {
                if v.sip.validate().is_ok() {
                    control.configure(&v.sip);
                    state.cluster_wide = Some(v.sip.cluster_wide);
                }
                state.config_version = Some(v.version);
            }
            Ok(_) => {}
            Err(err) => warn!(error = %err, "Sign-in security: the settings in Redis do not parse"),
        }
    }
    let cluster_wide = state.cluster_wide.unwrap_or(true);

    // The rules.
    let rules: Option<String> = redis::cmd("GET")
        .arg(storage.key(RULES_KEY))
        .query_async(&mut conn)
        .await
        .map_err(e)?;
    if let Some(rules) = rules {
        match serde_json::from_str::<VersionedRules>(&rules) {
            Ok(v) if state.rules_version != Some(v.version) => {
                control.set_rules(&v.rules);
                state.rules_version = Some(v.version);
            }
            Ok(_) => {}
            Err(err) => warn!(error = %err, "Sign-in security: the rules in Redis do not parse"),
        }
    }

    // The blocks made here: to the stream always, to the shared set when
    // blocks are shared.
    for mut block in control.take_new_blocks() {
        block.node = node.to_string();
        let json = serde_json::to_string(&block).unwrap_or_default();
        let _: () = redis::cmd("XADD")
            .arg(storage.key(EVENTS_KEY))
            .arg("MAXLEN")
            .arg("~")
            .arg(EVENTS_MAXLEN)
            .arg("*")
            .arg("block")
            .arg(&json)
            .query_async(&mut conn)
            .await
            .map_err(e)?;
        if cluster_wide {
            let _: () = redis::cmd("ZADD")
                .arg(storage.key(BLOCKED_KEY))
                .arg("GT")
                .arg(block.until)
                .arg(block.source.to_string())
                .query_async(&mut conn)
                .await
                .map_err(e)?;
        }
        debug!(source = %block.source, "Sign-in security: a block published");
    }

    // Lifted by hand since this node last looked, before the shared set so
    // a block made again afterwards stands.
    let lifted: Vec<(String, f64)> = redis::cmd("ZRANGEBYSCORE")
        .arg(storage.key(UNBLOCKS_KEY))
        .arg(format!("({}", state.unblocks_seen))
        .arg("+inf")
        .arg("WITHSCORES")
        .query_async(&mut conn)
        .await
        .map_err(e)?;
    for (source, at) in lifted {
        if let Ok(ip) = source.parse::<IpAddr>() {
            control.unblock(ip);
        }
        state.unblocks_seen = state.unblocks_seen.max(at as u64);
    }

    // Every node's blocks, still running.
    if cluster_wide {
        let wall = unix(SystemTime::now());
        let shared: Vec<(String, f64)> = redis::cmd("ZRANGEBYSCORE")
            .arg(storage.key(BLOCKED_KEY))
            .arg(format!("({wall}"))
            .arg("+inf")
            .arg("WITHSCORES")
            .query_async(&mut conn)
            .await
            .map_err(e)?;
        let shared: Vec<(IpAddr, u64)> = shared
            .into_iter()
            .filter_map(|(s, until)| Some((s.parse().ok()?, until as u64)))
            .collect();
        control.set_shared(&shared);
        let _: () = redis::cmd("ZREMRANGEBYSCORE")
            .arg(storage.key(BLOCKED_KEY))
            .arg("-inf")
            .arg(wall)
            .query_async(&mut conn)
            .await
            .map_err(e)?;
    }
    Ok(())
}

/// Write the platform's settings for every node (the admin); returns the
/// version written.
pub async fn write_settings(storage: &RedisStorage, sip: &SipBlockSettings) -> Result<u64, String> {
    let version = now_ms();
    let json = serde_json::to_string(&VersionedSettings {
        version,
        sip: sip.clone(),
    })
    .map_err(|e| e.to_string())?;
    let _: () = redis::cmd("SET")
        .arg(storage.key(CONFIG_KEY))
        .arg(json)
        .query_async(&mut storage.connection())
        .await
        .map_err(|e| e.to_string())?;
    Ok(version)
}

/// Write the allow and deny rules for every node (the admin).
pub async fn write_rules(storage: &RedisStorage, rules: &[SourceRule]) -> Result<u64, String> {
    let version = now_ms();
    let json = serde_json::to_string(&VersionedRules {
        version,
        rules: rules.to_vec(),
    })
    .map_err(|e| e.to_string())?;
    let _: () = redis::cmd("SET")
        .arg(storage.key(RULES_KEY))
        .arg(json)
        .query_async(&mut storage.connection())
        .await
        .map_err(|e| e.to_string())?;
    Ok(version)
}

/// Lift `source`'s block on every node (the admin).
pub async fn unblock(storage: &RedisStorage, source: IpAddr) -> Result<(), String> {
    let mut conn = storage.connection();
    let at = now_ms();
    let e = |e: redis::RedisError| e.to_string();
    let _: () = redis::cmd("ZREM")
        .arg(storage.key(BLOCKED_KEY))
        .arg(source.to_string())
        .query_async(&mut conn)
        .await
        .map_err(e)?;
    let _: () = redis::cmd("ZADD")
        .arg(storage.key(UNBLOCKS_KEY))
        .arg(at)
        .arg(source.to_string())
        .query_async(&mut conn)
        .await
        .map_err(e)?;
    let _: () = redis::cmd("ZREMRANGEBYSCORE")
        .arg(storage.key(UNBLOCKS_KEY))
        .arg("-inf")
        .arg(at.saturating_sub(UNBLOCK_KEEP_MS))
        .query_async(&mut conn)
        .await
        .map_err(e)?;
    Ok(())
}

/// The sources blocked now across the cluster, with each block's end.
pub async fn blocked(storage: &RedisStorage) -> Result<Vec<(IpAddr, u64)>, String> {
    let wall = unix(SystemTime::now());
    let list: Vec<(String, f64)> = redis::cmd("ZRANGEBYSCORE")
        .arg(storage.key(BLOCKED_KEY))
        .arg(format!("({wall}"))
        .arg("+inf")
        .arg("WITHSCORES")
        .query_async(&mut storage.connection())
        .await
        .map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .filter_map(|(s, until)| Some((s.parse().ok()?, until as u64)))
        .collect())
}

/// The blocks in the stream after `after` (a stream id, `0` for all), up
/// to `count`, each with its id.
pub async fn events(
    storage: &RedisStorage,
    after: &str,
    count: usize,
) -> Result<Vec<(String, BlockRecord)>, String> {
    let reply: redis::streams::StreamRangeReply = redis::cmd("XRANGE")
        .arg(storage.key(EVENTS_KEY))
        .arg(format!("({after}"))
        .arg("+")
        .arg("COUNT")
        .arg(count)
        .query_async(&mut storage.connection())
        .await
        .map_err(|e| e.to_string())?;
    Ok(reply
        .ids
        .into_iter()
        .filter_map(|entry| {
            let json: String = entry.get("block")?;
            Some((entry.id, serde_json::from_str(&json).ok()?))
        })
        .collect())
}
