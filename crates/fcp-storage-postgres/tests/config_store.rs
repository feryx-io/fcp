//! The configuration store made safe (`docs/CONFIGURATION_IN_DATABASE.md`,
//! C0): one version for every section, so no change is missed; the secrets
//! stored before it scrubbed from the rows and their history; and two nodes
//! sharing a section without taking each other's own settings. Gated on
//! `FCP_TEST_DATABASE_URL`; skipped with a notice when unset.

use fcp_core::config_store::ConfigStore;
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::db::TestDatabase;
use serde_json::json;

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
async fn an_edit_to_any_section_raises_the_services_version() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the config version test");
        return;
    };
    let store = storage(&db).await;
    // One section edited often, another once: per-row counts left the
    // second's below the first's, and the poll never saw it.
    for n in 0..5 {
        store
            .set_config(
                "ivr",
                "media",
                "_system",
                json!({"jitter_ms": n}),
                Some("seed"),
            )
            .await
            .unwrap();
    }
    let before = store.get_latest_version("ivr", "_system").await.unwrap();
    let flows = store
        .set_config(
            "ivr",
            "flows",
            "_system",
            json!({"max_steps": 9}),
            Some("alice"),
        )
        .await
        .unwrap();
    assert!(flows > before, "{flows} after {before}");
    assert_eq!(
        store.get_latest_version("ivr", "_system").await.unwrap(),
        flows
    );

    // Another service's edit spends the same sequence.
    let other = store
        .set_config("sbc", "lcr", "_system", json!({"enabled": true}), None)
        .await
        .unwrap();
    assert!(other > flows);
    db.drop_db().await;
}

#[tokio::test]
async fn the_migration_scrubs_secrets_from_rows_and_their_history() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the config scrub test");
        return;
    };
    let store = storage(&db).await;
    let strip = |value: serde_json::Value| {
        let pool = store.pool().clone();
        async move {
            sqlx::query_scalar::<_, serde_json::Value>("SELECT fcp_config_strip_secrets($1)")
                .bind(value)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(
        strip(json!({
            "api_key": "sk-1",
            "max_tokens": 100,
            "auth_token": null,
            "tokens": ["a", "b"],
            "token_ttl_secs": 30,
            "require_token": true,
            "s3": {"secret_key": "x", "bucket": "b"},
            "webhook": {"database_url": "postgresql://fcp:pw@db/fcp"},
            "hooks": [{"url": "https://h", "secret": "s"}],
        }))
        .await,
        json!({
            "max_tokens": 100,
            "token_ttl_secs": 30,
            "require_token": true,
            "s3": {"bucket": "b"},
            "webhook": {"database_url": "postgresql://fcp:***@db/fcp"},
            "hooks": [{"url": "https://h"}],
        })
    );

    // A row and its history as a release before C0 left them.
    sqlx::query(
        "INSERT INTO config_settings (service, section, tenant_id, value, version, seed) \
         VALUES ('conference', 'ai', '_system', $1, 1, $1)",
    )
    .bind(json!({"api_key": "sk-1", "model": "m"}))
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO config_audit_log (service, section, tenant_id, old_value, new_value, version) \
         VALUES ('conference', 'ai', '_system', $1, $1, 1)",
    )
    .bind(json!({"api_key": "sk-1", "model": "m"}))
    .execute(store.pool())
    .await
    .unwrap();
    // The migration's statements, run again over them.
    let sql = include_str!("../migrations/184_config_store_safety.sql");
    let scrub = &sql[sql.find("UPDATE config_settings").unwrap()..];
    sqlx::raw_sql(scrub).execute(store.pool()).await.unwrap();

    let row = store
        .get_config("conference", "ai", "_system")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.value, json!({"model": "m"}));
    let seed = store
        .get_seed("conference", "ai", "_system")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seed, json!({"model": "m"}));
    let history = store
        .get_audit_log(Some("conference"), "_system", Some("ai"), 10)
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].new_value, json!({"model": "m"}));
    assert_eq!(history[0].old_value, Some(json!({"model": "m"})));
    db.drop_db().await;
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Media {
    rtp_port_start: u16,
    public_ip: Option<String>,
    jitter_ms: u32,
    api_key: Option<String>,
}

#[tokio::test]
async fn two_nodes_share_a_section_and_keep_their_own_settings() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the shared section test");
        return;
    };
    let store = storage(&db).await;
    let node = |port: u16, ip: &str| Media {
        rtp_port_start: port,
        public_ip: Some(ip.into()),
        jitter_ms: 40,
        api_key: Some(format!("key-{port}")),
    };
    let a = fcp_core::load_section(&store, "ivr", "media", &node(20000, "1.1.1.1")).await;
    assert_eq!(a, node(20000, "1.1.1.1"));
    let row = store
        .get_config("ivr", "media", "_system")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.value,
        json!({"jitter_ms": 40}),
        "no node key or secret stored"
    );

    store
        .set_config(
            "ivr",
            "media",
            "_system",
            json!({"jitter_ms": 80}),
            Some("alice"),
        )
        .await
        .unwrap();
    let b = fcp_core::load_section(&store, "ivr", "media", &node(30000, "2.2.2.2")).await;
    assert_eq!(
        b,
        Media {
            jitter_ms: 80,
            ..node(30000, "2.2.2.2")
        }
    );
    let a = fcp_core::load_section(&store, "ivr", "media", &node(20000, "1.1.1.1")).await;
    assert_eq!((a.rtp_port_start, a.jitter_ms), (20000, 80));
    db.drop_db().await;
}
