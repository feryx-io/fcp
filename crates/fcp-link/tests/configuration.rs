//! A site's own settings seen from the cloud
//! (`docs/CONFIGURATION_IN_DATABASE.md` §5, C10): the site's admin keeps
//! them; its link carries the store's version, from the site's database,
//! and what each node runs on, from its beacon in the site's Redis, up on
//! the heartbeat, and the cloud shows them on the site, read-only, with the
//! restarts waiting. Gated on `FCP_TEST_DATABASE_URL` and
//! `FCP_TEST_REDIS_URL`.

mod common;

use common::{cloud_with_site_opts, eventually, CloudOptions};
use fcp_cluster::settings::SettingsBeacon;
use fcp_cluster::{ServiceBeacon, ServiceIdentity};
use fcp_core::service_health::SettingsStatus;
use fcp_core::settings::{
    NewSettingsChange, SettingAddress, SettingValue, SettingWrite, SettingsStore,
};
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::TestDatabase;
use std::sync::Arc;
use std::time::Duration;

const SOON: Duration = Duration::from_secs(30);

/// A call manager at the site, on the site's settings with a listener
/// changed since it started.
struct Pending(i64);

impl SettingsBeacon for Pending {
    fn version_seen(&self, _: Option<i64>) {}
    fn status(&self) -> Option<SettingsStatus> {
        Some(SettingsStatus {
            version: self.0,
            source: "admin".into(),
            pending_restart: vec!["sip.tcp_bind".into()],
            imported: true,
            ..Default::default()
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sites_configuration_reaches_the_cloud_read_only() {
    let Some(site_redis) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let Some(site_db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let cloud = cloud_with_site_opts(CloudOptions {
        site_database_url: Some(site_db.url()),
        site_redis_url: Some(site_redis.clone()),
        ..Default::default()
    })
    .await
    .expect("the database was there a moment ago");

    // The site's admin saved a change: the site's store is at version 1.
    let site_store = PostgresStorage::new(PostgresConfig {
        connection_string: site_db.url().to_string(),
        max_connections: 2,
        ..Default::default()
    })
    .await
    .unwrap();
    let change = site_store
        .save_settings_change(&NewSettingsChange {
            writes: vec![SettingWrite {
                address: SettingAddress::service("call-manager", "sip.tcp_bind"),
                value: Some(SettingValue::Value(serde_json::json!("0.0.0.0:5070"))),
            }],
            actor: "site-admin".into(),
            request_id: None,
            reverts: None,
        })
        .await
        .unwrap();
    let version = change.id;
    assert!(version > 0);

    // A node at the site runs on it, the listener waiting for its restart.
    let beacon = ServiceBeacon::new(ServiceIdentity::new("cm-site-1", "call_manager"))
        .settings(Arc::new(Pending(version)))
        .with_intervals(Duration::from_millis(500), 15)
        .start(fcp_storage_redis::RedisConfig {
            url: site_redis,
            key_prefix: "fcp:".into(),
        });

    let path = format!("/api/v1/sites/{}", cloud.site_id);
    eventually("the site's configuration on the cloud", SOON, || async {
        let (code, body) = cloud.admin_call("GET", &path, true, None).await;
        assert_eq!(code, 200, "{body}");
        body["configuration"]["version"] == version
            && body["configuration"]["nodes"]
                .as_array()
                .is_some_and(|n| n.iter().any(|n| n["node_id"] == "cm-site-1"))
    })
    .await;
    let (_, site) = cloud.admin_call("GET", &path, true, None).await;
    let node = site["configuration"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["node_id"] == "cm-site-1")
        .unwrap()
        .clone();
    assert_eq!(node["kind"], "call_manager", "{site}");
    assert_eq!(node["version"], version, "{site}");
    assert_eq!(node["source"], "admin", "{site}");
    assert_eq!(
        node["pending_restart"],
        serde_json::json!(["sip.tcp_bind"]),
        "{site}"
    );
    // The link reports no settings of its own here (it runs on its file):
    // only nodes on the store are listed.
    assert!(
        site["configuration"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["kind"] != "link"),
        "{site}"
    );

    // Platform settings do not cross: nothing in the cloud's store names
    // the site's change.
    let (code, cloud_settings) = cloud
        .admin_call("GET", "/api/v1/system/settings", false, None)
        .await;
    assert_eq!(code, 200, "{cloud_settings}");
    assert!(
        !cloud_settings.to_string().contains("0.0.0.0:5070"),
        "{cloud_settings}"
    );

    beacon.shutdown().await;
    cloud.finish().await;
}
