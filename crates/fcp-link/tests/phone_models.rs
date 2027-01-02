//! Phone models and templates at a site (`docs/PHONE_MODELS.md` §6, M4):
//! the platform's catalog and templates reach every site as the cloud keeps
//! them, with the tenant's own models and its copies of the platform's
//! templates; an edit and a delete at the cloud follow them down. Skipped
//! without `FCP_TEST_DATABASE_URL`.

mod common;

use common::{admin, cloud_with_site_opts, CloudOptions};
use fcp_testkit::TestDatabase;
use sqlx::{Connection, PgConnection};
use std::time::Duration;

async fn eventually(db: &str, what: &str, sql: &str, want: Option<&str>) {
    let mut conn = PgConnection::connect(db).await.unwrap();
    let mut last = None;
    for _ in 0..80 {
        last = sqlx::query_scalar::<_, Option<String>>(sqlx::AssertSqlSafe(sql.to_string()))
            .fetch_optional(&mut conn)
            .await
            .ok()
            .flatten()
            .flatten();
        if last.as_deref() == want {
            conn.close().await.ok();
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{what} never happened: last {last:?}, wanted {want:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_catalog_and_templates_reach_the_site() {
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
    let site = site_db.url();
    let tenant = cloud.tenant_id.clone();

    // A platform template, and a platform model naming it.
    let (code, template) = admin(
        cloud.http,
        "POST",
        "/api/v1/system/config-templates",
        None,
        Some(
            &serde_json::json!({
                "name": "Lab Snom",
                "vendor": "snom",
                "template_body": "<settings/>",
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(code, 201, "{template}");
    let template_id = template["id"].as_str().unwrap().to_string();
    let (code, model) = admin(
        cloud.http,
        "POST",
        "/api/v1/system/phone-models",
        None,
        Some(
            &serde_json::json!({
                "vendor": "snom", "name": "D999", "line_keys": 12, "blf": true,
                "template_id": template_id,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(code, 201, "{model}");
    let model_id = model["id"].as_str().unwrap().to_string();
    eventually(
        site,
        "the platform's model reaching the site",
        &format!(
            "SELECT template_id FROM phone_models WHERE id = '{model_id}' AND tenant_id IS NULL"
        ),
        Some(&template_id),
    )
    .await;
    eventually(
        site,
        "the platform's template reaching the site",
        &format!(
            "SELECT name FROM config_templates WHERE id = '{template_id}' AND tenant_id IS NULL"
        ),
        Some("Lab Snom"),
    )
    .await;

    // The tenant's own model, and its copy of the platform's template.
    let (code, own) = admin(
        cloud.http,
        "POST",
        "/api/v1/phone-models",
        Some(&tenant),
        Some(&serde_json::json!({"vendor": "snom", "name": "D998"}).to_string()),
    )
    .await;
    assert_eq!(code, 201, "{own}");
    let own_id = own["id"].as_str().unwrap().to_string();
    let (code, copy) = admin(
        cloud.http,
        "POST",
        &format!("/api/v1/config-templates/{template_id}/copy"),
        Some(&tenant),
        None,
    )
    .await;
    assert_eq!(code, 201, "{copy}");
    let copy_id = copy["id"].as_str().unwrap().to_string();
    eventually(
        site,
        "the tenant's model reaching the site",
        &format!("SELECT tenant_id FROM phone_models WHERE id = '{own_id}'"),
        Some(&tenant),
    )
    .await;
    eventually(
        site,
        "the tenant's copy reaching the site, naming what it overrides",
        &format!("SELECT overrides FROM config_templates WHERE id = '{copy_id}'"),
        Some(&template_id),
    )
    .await;

    // An edit at the cloud follows, and so does a delete.
    let (code, edited) = admin(
        cloud.http,
        "PUT",
        &format!("/api/v1/system/phone-models/{model_id}"),
        None,
        Some(
            &serde_json::json!({
                "vendor": "snom", "name": "D999", "aliases": ["D999W"], "line_keys": 24,
                "blf": true, "template_id": template_id,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(code, 200, "{edited}");
    eventually(
        site,
        "the edit reaching the site",
        &format!("SELECT line_keys::text FROM phone_models WHERE id = '{model_id}'"),
        Some("24"),
    )
    .await;
    let (code, _) = admin(
        cloud.http,
        "DELETE",
        &format!("/api/v1/phone-models/{own_id}"),
        Some(&tenant),
        None,
    )
    .await;
    assert_eq!(code, 204);
    eventually(
        site,
        "the delete reaching the site",
        &format!("SELECT id FROM phone_models WHERE id = '{own_id}'"),
        None,
    )
    .await;

    cloud.finish().await;
    site_db.drop_db().await;
}
