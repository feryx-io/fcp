//! The realm the stored digest hashes were made in, out of the old
//! operational configuration (migration 197): copied from the admin's
//! `config_settings` row, and recorded and read through the settings
//! store. Gated on `FCP_TEST_DATABASE_URL`; skipped with a notice when
//! unset.

use fcp_core::settings::SettingsStore;
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::db::TestDatabase;

async fn storage(db: &TestDatabase) -> PostgresStorage {
    PostgresStorage::new(PostgresConfig {
        connection_string: db.url().to_string(),
        max_connections: 2,
        ..Default::default()
    })
    .await
    .expect("storage")
}

#[tokio::test]
async fn the_admins_realm_record_moves_out_of_config_settings() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the realm record test");
        return;
    };
    let store = storage(&db).await;
    assert_eq!(store.recorded_sip_realm().await.unwrap(), None);

    // A database from before: the admin's row in config_settings, and the
    // migration run on it.
    sqlx::query(
        "INSERT INTO config_settings (service, section, tenant_id, value, version, updated_by)
         VALUES ('admin', 'sip', '_system', '{\"realm\": \"pbx.example.com\"}', 1, 'admin'),
                ('call-manager', 'registrar', '_system', '{\"realm\": \"other\"}', 2, 'cm')",
    )
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/197_sip_hash_realm.sql"))
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(
        store.recorded_sip_realm().await.unwrap().as_deref(),
        Some("pbx.example.com")
    );

    // Run again, it keeps what the admin has recorded since.
    store.record_sip_realm("fcp.example.net").await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/197_sip_hash_realm.sql"))
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(
        store.recorded_sip_realm().await.unwrap().as_deref(),
        Some("fcp.example.net")
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sip_hash_realm")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 1);
}
