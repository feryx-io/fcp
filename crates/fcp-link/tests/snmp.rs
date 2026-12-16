//! A site's own SNMP destinations (`docs/SNMP.md` §2.8, N7): made in the
//! cloud on the site's page, carried down the link with their secrets, and
//! kept at the site as its platform's destinations, which its events server
//! and nodes send to. Another site's of the same tenant never arrive, and a
//! change or a removal in the cloud follows.
//! Gated on `FCP_TEST_DATABASE_URL`.

mod common;

use common::{cloud_with_site_opts, eventually, CloudOptions};
use fcp_core::snmp::SnmpStore;
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::TestDatabase;
use serde_json::json;
use std::time::Duration;

const SOON: Duration = Duration::from_secs(30);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sites_own_destinations_reach_it_and_no_other_sites() {
    let Some(site_db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let cloud = cloud_with_site_opts(CloudOptions {
        site_database_url: Some(site_db.url()),
        ..Default::default()
    })
    .await
    .expect("the database was there a moment ago");
    let site = PostgresStorage::new(PostgresConfig {
        connection_string: site_db.url().to_string(),
        read_replica_url: None,
        max_replica_lag: Duration::from_secs(5),
        max_connections: 4,
        connection_timeout: Duration::from_secs(30),
        encryption: None,
    })
    .await
    .unwrap();

    // The tenant's other site, never enrolled here.
    let (code, other) = cloud
        .admin_call(
            "POST",
            "/api/v1/sites",
            true,
            Some(&json!({ "name": "acme-branch" }).to_string()),
        )
        .await;
    assert!((200..300).contains(&code), "{other}");
    let other_id = other["id"].as_str().unwrap().to_string();

    let make = |site_id: String, name: &'static str, community: &'static str| {
        let cloud = &cloud;
        async move {
            let (code, made) = cloud
                .admin_call(
                    "POST",
                    &format!("/api/v1/sites/{site_id}/snmp/destinations"),
                    true,
                    Some(
                        &json!({ "name": name, "host": "10.9.0.5", "version": "v2c",
                                 "community": community })
                        .to_string(),
                    ),
                )
                .await;
            assert_eq!(code, 201, "{made}");
            made["id"].as_str().unwrap().to_string()
        }
    };
    let ours = make(cloud.site_id.clone(), "HQ NOC", "hq-secret").await;
    let theirs = make(other_id, "Branch NOC", "branch-secret").await;

    eventually("the site's destination reaching it", SOON, || async {
        site.get_snmp_destination(&ours).await.unwrap().is_some()
    })
    .await;
    let kept = site.get_snmp_destination(&ours).await.unwrap().unwrap();
    assert_eq!(kept.destination.name, "HQ NOC");
    assert_eq!(kept.destination.community.as_deref(), Some("hq-secret"));
    assert!(
        site.get_snmp_destination(&theirs).await.unwrap().is_none(),
        "another site's destination is not this site's"
    );
    assert_eq!(site.list_snmp_destinations().await.unwrap().len(), 1);

    // A change in the cloud follows, its community kept.
    let (code, changed) = cloud
        .admin_call(
            "PUT",
            &format!("/api/v1/sites/{}/snmp/destinations/{ours}", cloud.site_id),
            true,
            Some(
                &json!({ "name": "HQ NOC", "host": "10.9.0.9", "version": "v2c",
                         "filter": { "min_severity": "major" } })
                .to_string(),
            ),
        )
        .await;
    assert_eq!(code, 200, "{changed}");
    eventually("the change reaching the site", SOON, || async {
        site.get_snmp_destination(&ours)
            .await
            .unwrap()
            .is_some_and(|d| {
                d.destination.host == "10.9.0.9"
                    && d.destination.community.as_deref() == Some("hq-secret")
                    && d.destination.filter.min_severity.as_deref() == Some("major")
            })
    })
    .await;

    // Removed in the cloud: gone at the site.
    let (code, gone) = cloud
        .admin_call(
            "DELETE",
            &format!("/api/v1/sites/{}/snmp/destinations/{ours}", cloud.site_id),
            true,
            None,
        )
        .await;
    assert_eq!(code, 204, "{gone}");
    eventually("the removal reaching the site", SOON, || async {
        site.get_snmp_destination(&ours).await.unwrap().is_none()
    })
    .await;
}
