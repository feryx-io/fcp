//! The old operational configuration, taken out in two releases
//! (`docs/CONFIGURATION_IN_DATABASE.md`, after C10): the realm the stored
//! digest hashes were made in copied out of `config_settings` (migration
//! 197) and read through the settings store, then the tables dropped
//! (migration 198) — refused while `config_settings` holds service rows
//! the settings store never imported. Each migration is run again on a
//! `config_settings` made as an older database has it. Gated on
//! `FCP_TEST_DATABASE_URL`; skipped with a notice when unset.

use fcp_core::settings::SettingsStore;
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::db::TestDatabase;

const REALM: &str = include_str!("../migrations/197_sip_hash_realm.sql");
const DROP: &str = include_str!("../migrations/198_drop_config_tables.sql");

async fn storage(db: &TestDatabase) -> PostgresStorage {
    PostgresStorage::new(PostgresConfig {
        connection_string: db.url().to_string(),
        max_connections: 2,
        ..Default::default()
    })
    .await
    .expect("storage")
}

/// `config_settings` as a database from before v0.25.783 has it.
async fn old_table(store: &PostgresStorage) {
    sqlx::raw_sql(
        "CREATE TABLE config_settings (
             id BIGSERIAL PRIMARY KEY, service TEXT NOT NULL, section TEXT NOT NULL,
             tenant_id TEXT NOT NULL DEFAULT '_system', value JSONB NOT NULL,
             version BIGINT NOT NULL DEFAULT 1,
             updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(), updated_by TEXT);
         CREATE TABLE config_audit_log (id BIGSERIAL PRIMARY KEY);",
    )
    .execute(store.pool())
    .await
    .unwrap();
}

async fn exists(store: &PostgresStorage, table: &str) -> bool {
    sqlx::query_scalar::<_, Option<String>>("SELECT to_regclass($1)::text")
        .bind(table)
        .fetch_one(store.pool())
        .await
        .unwrap()
        .is_some()
}

#[tokio::test]
async fn the_realm_moves_out_and_the_tables_go_once_imported() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the old configuration tables test");
        return;
    };
    let store = storage(&db).await;
    assert!(!exists(&store, "config_settings").await);
    assert!(!exists(&store, "config_audit_log").await);
    assert_eq!(store.recorded_sip_realm().await.unwrap(), None);

    // The admin's realm row and a call manager's section, never imported.
    old_table(&store).await;
    sqlx::query(
        "INSERT INTO config_settings (service, section, tenant_id, value)
         VALUES ('admin', 'sip', '_system', '{\"realm\": \"pbx.example.com\"}'),
                ('call-manager', 'registrar', '_system', '{\"realm\": \"other\"}')",
    )
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::raw_sql(REALM).execute(store.pool()).await.unwrap();
    assert_eq!(
        store.recorded_sip_realm().await.unwrap().as_deref(),
        Some("pbx.example.com")
    );
    // Run again, it keeps what the admin has recorded since.
    store.record_sip_realm("fcp.example.net").await.unwrap();
    sqlx::raw_sql(REALM).execute(store.pool()).await.unwrap();
    assert_eq!(
        store.recorded_sip_realm().await.unwrap().as_deref(),
        Some("fcp.example.net")
    );

    // Not imported: refused, the tables kept.
    let refused = sqlx::raw_sql(DROP).execute(store.pool()).await.unwrap_err();
    assert!(refused.to_string().contains("v0.25.782"), "{refused}");
    assert!(exists(&store, "config_settings").await);

    // Imported by the admin of v0.25.782: dropped, the realm kept.
    sqlx::query("INSERT INTO settings_imports (source, once, actor) VALUES ('config_settings', 'config_settings', 'fcp-admin (upgrade import)')")
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::raw_sql(DROP).execute(store.pool()).await.unwrap();
    assert!(!exists(&store, "config_settings").await);
    assert!(!exists(&store, "config_audit_log").await);
    assert_eq!(
        store.recorded_sip_realm().await.unwrap().as_deref(),
        Some("fcp.example.net")
    );

    // A database whose old store held only tenants' rows, or nothing: no
    // import is owed.
    old_table(&store).await;
    sqlx::query("INSERT INTO config_settings (service, section, tenant_id, value) VALUES ('ivr', 'media', 'tenant-x', '{}')")
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::query("DELETE FROM settings_imports")
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::raw_sql(DROP).execute(store.pool()).await.unwrap();
    assert!(!exists(&store, "config_settings").await);

    // A database of v0.25.781 started fresh: the admin recorded its realm
    // in the old store after its first start had nothing to import. The
    // realm moves out, and the tables go without v0.25.782 between.
    old_table(&store).await;
    sqlx::query("DELETE FROM sip_hash_realm")
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO config_settings (service, section, tenant_id, value) \
         VALUES ('admin', 'sip', '_system', '{\"realm\": \"fresh.example\"}')",
    )
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::raw_sql(REALM).execute(store.pool()).await.unwrap();
    sqlx::raw_sql(DROP).execute(store.pool()).await.unwrap();
    assert!(!exists(&store, "config_settings").await);
    assert_eq!(
        store.recorded_sip_realm().await.unwrap().as_deref(),
        Some("fresh.example")
    );
}
