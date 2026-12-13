//! What the link carries up is made again when its settings change
//! (`docs/LIVE_SETTINGS.md` L4): the event forwarder switched off and on,
//! the shipper made again with a new batch, without a restart. The test's
//! admin stands in for the site's as the link's settings store. Gated on
//! `FCP_TEST_DATABASE_URL` and `FCP_TEST_REDIS_URL`.

mod common;

use common::{admin, cloud_with_site_opts, CloudOptions, A_WHILE};
use fcp_testkit::cluster::private_redis_url;
use fcp_testkit::smoke::loopback;
use serde_json::{json, Value};

async fn status(port: u16) -> Value {
    let (_, body) = fcp_testkit::smoke::http_request("GET", &loopback(port, "/status"), &[], None)
        .await
        .unwrap();
    serde_json::from_str(&body).unwrap_or(Value::Null)
}

async fn eventually(what: &str, check: impl AsyncFn() -> bool) {
    let deadline = tokio::time::Instant::now() + A_WHILE;
    while !check().await {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_link_carries_follows_its_settings() {
    let Some(redis) = private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping");
        return;
    };
    let Some(cloud) = cloud_with_site_opts(CloudOptions {
        cloud_redis_url: Some(redis.clone()),
        site_redis_url: Some(redis),
        link_settings: true,
        ..Default::default()
    })
    .await
    else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let link = cloud.link_health;
    eventually("the event forwarder running", async || {
        status(link).await["events"].is_object()
    })
    .await;

    let save = async |key: &str, value: Value| {
        let body = json!({"changes": [{"layer": "service", "service": "link", "key": key, "value": value}]});
        let (code, answer) = admin(
            cloud.http,
            "PUT",
            "/api/v1/system/settings",
            None,
            Some(&body.to_string()),
        )
        .await;
        assert_eq!(code, 200, "{key}: {answer}");
    };
    save("site.forward_events", json!(false)).await;
    eventually("the event forwarder stopped", async || {
        status(link).await["events"].is_null()
    })
    .await;
    save("site.forward_events", json!(true)).await;
    eventually("the event forwarder back", async || {
        status(link).await["events"].is_object()
    })
    .await;
    // Still carrying: heartbeats go on being answered.
    let sent = status(link).await["heartbeats_sent"].as_u64().unwrap();
    eventually("heartbeats after the change", async || {
        status(link).await["heartbeats_sent"].as_u64().unwrap() > sent + 1
    })
    .await;
    cloud.finish().await;
}
