//! A user's own changes at a site (#623): their calling settings (DND,
//! forwards, …) and their profile (the fields `/me/profile` sets) cross
//! up to the cloud as contacts and presence do, and the cloud's later
//! changes to the same user no longer undo them. Each side takes the
//! other's copy only when it is newer, so a change's echo is let go. A
//! picture stays where its file is.
//! Gated on `FCP_TEST_DATABASE_URL`; skipped with a notice when unset.

mod common;

use common::{cloud_with_site_opts, eventually, CloudOptions};
use fcp_core::storage::{CredentialStore, User};
use fcp_core::{CallTarget, CallingSettings, CallingStore, TenantId, UserId};
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::TestDatabase;
use std::time::{Duration, SystemTime};

const SOON: Duration = Duration::from_secs(30);

async fn storage(url: &str) -> PostgresStorage {
    PostgresStorage::new(PostgresConfig {
        connection_string: url.to_string(),
        read_replica_url: None,
        max_replica_lag: Duration::from_secs(5),
        max_connections: 4,
        connection_timeout: Duration::from_secs(30),
        encryption: None,
    })
    .await
    .expect("the database")
}

async fn settings_on(store: &PostgresStorage, tenant: TenantId, user: UserId) -> CallingSettings {
    store
        .get_calling_settings(&tenant, &user)
        .await
        .unwrap()
        .unwrap_or_else(|| CallingSettings::defaults(tenant, user))
}

async fn user_on(store: &PostgresStorage, user: &UserId) -> User {
    store.get_user_by_id(user).await.unwrap().expect("the user")
}

/// How many times the cloud journalled the row: what it sent down.
async fn journalled(cloud: &PostgresStorage, table: &str, id: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sync_journal WHERE table_name = $1 AND row_id = $2")
        .bind(table)
        .bind(id)
        .fetch_one(cloud.pool())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_users_own_changes_at_a_site_reach_the_cloud_and_stay() {
    let Some(site_db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the user settings test");
        return;
    };
    let cloud = cloud_with_site_opts(CloudOptions {
        site_database_url: Some(site_db.url()),
        ..Default::default()
    })
    .await
    .expect("the database was there a moment ago");
    let tenant: TenantId = cloud.tenant_id.parse().unwrap();
    let cloud_db = storage(cloud.db.url()).await;
    let site = storage(site_db.url()).await;

    // Alice, made in the cloud with a picture there, and synced to her
    // site.
    let epoch = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut alice: User = serde_json::from_value(serde_json::json!({
        "username": "alice", "password": "Alice-pw-1", "tenant_id": tenant,
        "enabled": true, "created_at": epoch, "updated_at": epoch,
        "display_name": "Alice",
    }))
    .unwrap();
    alice.profile_picture = Some("cloud.png".into());
    let user = alice.id;
    let row = user.to_string();
    cloud_db.put_user(alice).await.unwrap();
    eventually("Alice reaching the site", SOON, || async {
        site.get_user_by_id(&user).await.unwrap().is_some()
    })
    .await;
    // The cloud's picture file is not at the site: its name stays behind.
    assert_eq!(user_on(&site, &user).await.profile_picture, None);

    // Up: DND set at the site (the app, the portal or *78) reaches the
    // cloud.
    let mut here = settings_on(&site, tenant, user).await;
    here.dnd = true;
    here.updated_at = SystemTime::now();
    site.put_calling_settings(here.clone()).await.unwrap();
    eventually("the site's DND reaching the cloud", SOON, || async {
        settings_on(&cloud_db, tenant, user).await.dnd
    })
    .await;

    // Up: a profile changed at the site reaches the cloud, the rest of
    // the cloud's row untouched.
    let mut me = user_on(&site, &user).await;
    me.display_name = Some("Alice at the branch".into());
    me.timezone = "Europe/London".into();
    me.updated_at = SystemTime::now();
    site.put_user(me).await.unwrap();
    let stamped = user_on(&site, &user).await.profile_updated_at;
    assert!(stamped.is_some(), "a profile change is stamped");
    eventually("the site's profile reaching the cloud", SOON, || async {
        let u = user_on(&cloud_db, &user).await;
        u.display_name.as_deref() == Some("Alice at the branch") && u.timezone == "Europe/London"
    })
    .await;
    let at_cloud = user_on(&cloud_db, &user).await;
    assert_eq!(at_cloud.profile_updated_at, stamped, "the site's time kept");
    assert_eq!(at_cloud.profile_picture.as_deref(), Some("cloud.png"));

    // The cloud changes something else about Alice: it reaches the site
    // and neither her DND nor her profile is undone.
    let mut admin = user_on(&cloud_db, &user).await;
    admin.job_title = Some("Engineer".into());
    admin.updated_at = SystemTime::now();
    cloud_db.put_user(admin).await.unwrap();
    let mut forwarded = settings_on(&cloud_db, tenant, user).await;
    forwarded.forward_all = Some(CallTarget::Extension("200".into()));
    forwarded.updated_at = SystemTime::now();
    cloud_db.put_calling_settings(forwarded).await.unwrap();
    eventually("the cloud's changes reaching the site", SOON, || async {
        user_on(&site, &user).await.job_title.as_deref() == Some("Engineer")
            && settings_on(&site, tenant, user).await.forward_all
                == Some(CallTarget::Extension("200".into()))
    })
    .await;
    let s = settings_on(&site, tenant, user).await;
    assert!(s.dnd, "DND set at the site is kept");
    let u = user_on(&site, &user).await;
    assert_eq!(u.display_name.as_deref(), Some("Alice at the branch"));
    assert_eq!(u.timezone, "Europe/London");

    // A picture set at the site stays there through the cloud's changes.
    let mut pic = user_on(&site, &user).await;
    pic.profile_picture = Some("site.png".into());
    site.put_user(pic).await.unwrap();
    let mut admin = user_on(&cloud_db, &user).await;
    admin.job_title = Some("Lead".into());
    cloud_db.put_user(admin).await.unwrap();
    eventually(
        "the cloud's next change reaching the site",
        SOON,
        || async { user_on(&site, &user).await.job_title.as_deref() == Some("Lead") },
    )
    .await;
    assert_eq!(
        user_on(&site, &user).await.profile_picture.as_deref(),
        Some("site.png")
    );
    assert_eq!(
        user_on(&cloud_db, &user).await.profile_picture.as_deref(),
        Some("cloud.png")
    );

    // Down: the cloud's later profile change reaches the site.
    let mut admin = user_on(&cloud_db, &user).await;
    admin.display_name = Some("Alice Smith".into());
    cloud_db.put_user(admin).await.unwrap();
    eventually("the cloud's profile reaching the site", SOON, || async {
        user_on(&site, &user).await.display_name.as_deref() == Some("Alice Smith")
    })
    .await;

    // No echo: once settled, nothing more crosses either way.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let users = journalled(&cloud_db, "users", &row).await;
    let calling = journalled(&cloud_db, "user_calling_settings", &row).await;
    // The cloud's settings were written twice (the site's DND taken, its
    // own forward); a write let go journals nothing.
    assert_eq!(calling, 2);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(journalled(&cloud_db, "users", &row).await, users);
    assert_eq!(
        journalled(&cloud_db, "user_calling_settings", &row).await,
        calling
    );

    // An older copy is let go on either side.
    let mut stale = settings_on(&cloud_db, tenant, user).await;
    stale.dnd = false;
    stale.updated_at = SystemTime::UNIX_EPOCH + Duration::from_secs(epoch - 60);
    assert!(!cloud_db
        .put_calling_settings_if_newer(stale.clone())
        .await
        .unwrap());
    assert!(!site.put_calling_settings_if_newer(stale).await.unwrap());
    assert!(settings_on(&cloud_db, tenant, user).await.dnd);

    cloud.finish().await;
}
