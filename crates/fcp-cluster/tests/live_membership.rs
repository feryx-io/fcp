//! Membership taking its settings live (`docs/LIVE_SETTINGS.md` L5), against
//! a real Redis: a new region and address reach the peers with the next
//! heartbeat under the same node id, a new TTL is written with it, and a
//! node turned out of the cluster leaves it and comes back. Gated on
//! `FCP_TEST_REDIS_URL`; skipped with a notice when unset.

use fcp_cluster::{ClusterManager, ClusterMember, Membership};
use fcp_storage_redis::{RedisConfig, RedisStorage};
use std::time::Duration;

fn member(id: &str) -> ClusterMember {
    ClusterMember {
        heartbeat: None,
        node_id: id.to_string(),
        node_type: "ivr".to_string(),
        http_address: "127.0.0.1:8080".parse().unwrap(),
        sip_address: "127.0.0.1:5060".parse().unwrap(),
        sip_tls_address: None,
        capabilities: Vec::new(),
        active_calls: 0,
        started_at: 0,
        version: "test".to_string(),
        public_url: None,
        capacity: None,
        draining: false,
        region: Some("us-east".to_string()),
        video_budget: Vec::new(),
        registering_trunks: Vec::new(),
        view: None,
    }
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn ttl_of(storage: &RedisStorage, node: &str) -> i64 {
    let mut conn = storage.connection();
    redis::cmd("TTL")
        .arg(storage.key(&format!("cluster:node:{node}")))
        .query_async(&mut conn)
        .await
        .unwrap()
}

#[tokio::test]
async fn membership_follows_its_settings_under_the_same_node_id() {
    let Ok(url) = std::env::var("FCP_TEST_REDIS_URL") else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping live membership test");
        return;
    };
    let prefix = format!("test:{}:", uuid::Uuid::new_v4().simple());
    let storage = || async {
        RedisStorage::new(RedisConfig {
            url: url.clone(),
            key_prefix: prefix.clone(),
        })
        .await
        .expect("connect to redis")
    };
    let peer = ClusterManager::new(storage().await, member("peer")).with_intervals(1, 5);
    let node = ClusterManager::new(storage().await, member("node")).with_intervals(1, 5);
    let raw = storage().await;
    let (_p, _n) = (peer.start(), node.start());
    eventually("the peer sees the node", || {
        peer.get_member("node").is_some()
    })
    .await;

    // A new region, address and TTL: the same node, advertised anew.
    let mut m = node.membership();
    m.region = Some("eu-west".to_string());
    m.http_address = "127.0.0.1:9090".parse().unwrap();
    m.heartbeat_ttl_secs = 30;
    assert!(node.reconfigure(m.clone()));
    assert!(!node.reconfigure(m.clone()), "nothing new the second time");
    eventually("the peer sees the new region and address", || {
        peer.get_member("node").is_some_and(|n| {
            n.region.as_deref() == Some("eu-west") && n.http_address.port() == 9090
        })
    })
    .await;
    assert_eq!(node.region().as_deref(), Some("eu-west"));
    assert!(ttl_of(&raw, "node").await > 5, "the new TTL is written");

    // Out of the cluster: its record goes, and it no longer sees peers.
    m.joined = false;
    node.reconfigure(m.clone());
    eventually("the peer sees the node leave", || {
        peer.get_member("node").is_none()
    })
    .await;
    eventually("the node forgets its peers", || node.members().is_empty()).await;
    assert_eq!(ttl_of(&raw, "node").await, -2, "no record left behind");

    // And back, under the same node id.
    m.joined = true;
    node.reconfigure(m);
    eventually("the node is back", || peer.get_member("node").is_some()).await;
    eventually("and sees its peer again", || {
        node.get_member("peer").is_some()
    })
    .await;

    // A new interval starts the beat again.
    let mut faster = node.membership();
    faster.heartbeat_interval_secs = 2;
    node.reconfigure(faster);
    assert_eq!(node.heartbeat_interval_secs(), 2);

    peer.shutdown().await;
    node.shutdown().await;
}

#[tokio::test]
async fn a_node_out_of_the_cluster_owns_every_trunk_it_loaded() {
    let Ok(url) = std::env::var("FCP_TEST_REDIS_URL") else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let storage = RedisStorage::new(RedisConfig {
        url,
        key_prefix: format!("test:{}:", uuid::Uuid::new_v4().simple()),
    })
    .await
    .expect("connect to redis");
    let node = ClusterManager::new(storage, member("alone")).with_joined(false);
    node.set_registering_trunks(vec!["trunk-1".to_string()]);
    assert_eq!(node.trunk_owner("trunk-1").as_deref(), Some("alone"));
    assert_eq!(node.trunk_owner("trunk-2"), None);
    let m: Membership = node.membership();
    assert!(!m.joined);
}
