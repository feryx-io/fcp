//! A site's database seen from the cloud (`docs/STORAGE_MONITORING.md` T5):
//! its size and largest tables, read by its link and carried on the
//! heartbeat, listed on the cloud's `/system/storage/sites`. Its disks come
//! up with its services. Gated on `FCP_TEST_DATABASE_URL`.

mod common;

use common::{cloud_with_site_opts, eventually, CloudOptions};
use fcp_testkit::TestDatabase;
use std::time::Duration;

const SOON: Duration = Duration::from_secs(30);

#[tokio::test]
async fn a_sites_database_size_reaches_the_cloud() {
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

    eventually("the site's database on the cloud", SOON, || async {
        let (code, body) = cloud
            .admin_call("GET", "/api/v1/system/storage/sites", false, None)
            .await;
        assert_eq!(code, 200, "{body}");
        body["data"].as_array().is_some_and(|l| {
            l.iter().any(|s| {
                s["site_id"] == cloud.site_id
                    && s["size_bytes"].as_u64().is_some_and(|b| b > 0)
                    && s["tables"].as_array().is_some_and(|t| !t.is_empty())
            })
        })
    })
    .await;
    cloud.finish().await;
}
