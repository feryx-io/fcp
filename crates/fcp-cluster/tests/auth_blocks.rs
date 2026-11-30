//! Sign-in security across nodes (`docs/SIGN_IN_SECURITY.md` S1): a block
//! one node makes is refused at another and at a node started afterwards,
//! recorded on the stream for the admin, lifted everywhere by hand; the
//! platform's limits and rules reach every node once per version; and with
//! blocks not shared, they stay where they were made. Against a real
//! Redis, gated on `FCP_TEST_REDIS_URL`; skipped with a notice when unset.

use fcp_cluster::auth_blocks::{self, SyncState};
use fcp_core::sign_in_security::{
    unix, AuthBlockControl, BlockRecord, RuleAction, SipBlockSettings, SourceRule,
};
use fcp_storage_redis::{RedisConfig, RedisStorage};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::SystemTime;

/// A node's table as the loop sees it, recording what it was told.
#[derive(Default)]
struct Node {
    pending: Mutex<Vec<BlockRecord>>,
    configured: Mutex<Vec<SipBlockSettings>>,
    shared: Mutex<Vec<IpAddr>>,
    unblocked: Mutex<Vec<IpAddr>>,
    rules: Mutex<Vec<SourceRule>>,
}

impl Node {
    fn blocks(&self, source: &str, until_in: u64) {
        let at = unix(SystemTime::now());
        self.pending.lock().unwrap().push(BlockRecord {
            source: source.parse().unwrap(),
            node: String::new(),
            failures: 20,
            usernames: vec!["admin".into(), "100".into()],
            realm: Some("fcp.local".into()),
            at,
            until: at + until_in,
            repeat: 0,
            reason: Default::default(),
        });
    }
    fn refuses(&self, source: &str) -> bool {
        let ip: IpAddr = source.parse().unwrap();
        self.shared.lock().unwrap().contains(&ip) && !self.unblocked.lock().unwrap().contains(&ip)
    }
}

impl AuthBlockControl for Node {
    fn configure(&self, settings: &SipBlockSettings) {
        self.configured.lock().unwrap().push(settings.clone());
    }
    fn take_new_blocks(&self) -> Vec<BlockRecord> {
        std::mem::take(&mut *self.pending.lock().unwrap())
    }
    fn set_shared(&self, blocked: &[(IpAddr, u64)]) {
        let mut shared = self.shared.lock().unwrap();
        for (ip, _) in blocked {
            if !shared.contains(ip) {
                shared.push(*ip);
            }
        }
    }
    fn unblock(&self, source: IpAddr) {
        self.unblocked.lock().unwrap().push(source);
        self.shared.lock().unwrap().retain(|ip| *ip != source);
    }
    fn set_rules(&self, rules: &[SourceRule]) {
        *self.rules.lock().unwrap() = rules.to_vec();
    }
}

#[tokio::test]
async fn blocks_limits_and_rules_reach_every_node() {
    let Ok(url) = std::env::var("FCP_TEST_REDIS_URL") else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping the sign-in security sync test");
        return;
    };
    let storage = RedisStorage::new(RedisConfig {
        url,
        key_prefix: format!("authblk-{}:", uuid::Uuid::new_v4()),
    })
    .await
    .expect("connect to redis");

    let (a, b) = (Node::default(), Node::default());
    let (mut sa, mut sb) = (SyncState::default(), SyncState::default());

    // A blocks a scanner: the cluster set and the stream have it, B refuses it.
    a.blocks("198.51.100.7", 600);
    auth_blocks::sync(&storage, "cm-1", &a, &mut sa)
        .await
        .unwrap();
    let blocked = auth_blocks::blocked(&storage).await.unwrap();
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    let events = auth_blocks::events(&storage, "0", 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].1.node, "cm-1", "the stream names the node");
    assert_eq!(events[0].1.usernames, vec!["admin", "100"]);
    auth_blocks::sync(&storage, "reg-1", &b, &mut sb)
        .await
        .unwrap();
    assert!(
        b.refuses("198.51.100.7"),
        "a block on one node is a block on every node"
    );

    // A node started afterwards takes it on its first round.
    let c = Node::default();
    auth_blocks::sync(&storage, "cm-2", &c, &mut SyncState::default())
        .await
        .unwrap();
    assert!(c.refuses("198.51.100.7"));

    // The platform's limits and rules: applied once per version.
    let strict = SipBlockSettings {
        max_failures: 5,
        window_secs: 120,
        block_secs: 3600,
        ..SipBlockSettings::default()
    };
    auth_blocks::write_settings(&storage, &strict)
        .await
        .unwrap();
    auth_blocks::write_rules(
        &storage,
        &[SourceRule {
            network: "203.0.113.0/24".parse().unwrap(),
            action: RuleAction::Allow,
            expires_at: None,
        }],
    )
    .await
    .unwrap();
    for _ in 0..2 {
        auth_blocks::sync(&storage, "cm-1", &a, &mut sa)
            .await
            .unwrap();
        auth_blocks::sync(&storage, "reg-1", &b, &mut sb)
            .await
            .unwrap();
    }
    assert_eq!(*a.configured.lock().unwrap(), vec![strict.clone()], "once");
    assert_eq!(*b.configured.lock().unwrap(), vec![strict.clone()]);
    assert_eq!(b.rules.lock().unwrap().len(), 1);

    // Lifted by hand: gone from the set, and every node lets it go.
    auth_blocks::unblock(&storage, "198.51.100.7".parse().unwrap())
        .await
        .unwrap();
    auth_blocks::sync(&storage, "reg-1", &b, &mut sb)
        .await
        .unwrap();
    auth_blocks::sync(&storage, "cm-1", &a, &mut sa)
        .await
        .unwrap();
    assert!(!b.refuses("198.51.100.7"));
    assert!(auth_blocks::blocked(&storage).await.unwrap().is_empty());

    // Not shared: a block stays on its node, and is still recorded.
    auth_blocks::write_settings(
        &storage,
        &SipBlockSettings {
            cluster_wide: false,
            ..strict
        },
    )
    .await
    .unwrap();
    auth_blocks::sync(&storage, "cm-1", &a, &mut sa)
        .await
        .unwrap();
    a.blocks("192.0.2.99", 600);
    auth_blocks::sync(&storage, "cm-1", &a, &mut sa)
        .await
        .unwrap();
    auth_blocks::sync(&storage, "reg-1", &b, &mut sb)
        .await
        .unwrap();
    assert!(!b.refuses("192.0.2.99"), "not shared");
    assert!(auth_blocks::blocked(&storage).await.unwrap().is_empty());
    let after = &events[0].0;
    let later = auth_blocks::events(&storage, after, 10).await.unwrap();
    assert_eq!(later.len(), 1, "still recorded for the admin");
    assert_eq!(later[0].1.source.to_string(), "192.0.2.99");
}
