//! The settings store (`docs/CONFIGURATION_IN_DATABASE.md` §2.4, C2a): a
//! row per key and layer, a secret sealed in its own row and never in the
//! history, one version for each change, removals counted, and the history
//! grouped by change. Gated on `FCP_TEST_DATABASE_URL`; skipped with a
//! notice when unset.

use fcp_core::settings::{
    ConflictSeen, NewSettingsChange, NewSettingsConflict, NewSettingsImport, SettingAddress,
    SettingValue, SettingWrite, SettingsStore,
};
use fcp_core::EncryptionStore;
use fcp_crypto::EncryptionSettings;
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::db::TestDatabase;
use serde_json::json;

const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

async fn storage(db: &TestDatabase) -> PostgresStorage {
    PostgresStorage::new(PostgresConfig {
        connection_string: db.url().to_string(),
        max_connections: 2,
        encryption: Some(EncryptionSettings::local_from_base64(KEY).unwrap()),
        ..Default::default()
    })
    .await
    .expect("storage")
}

fn change(writes: Vec<(SettingAddress, Option<SettingValue>)>, actor: &str) -> NewSettingsChange {
    NewSettingsChange {
        writes: writes
            .into_iter()
            .map(|(address, value)| SettingWrite { address, value })
            .collect(),
        actor: actor.into(),
        request_id: Some("req-1".into()),
        reverts: None,
    }
}

#[tokio::test]
async fn settings_are_kept_by_key_and_layer_with_their_history() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the settings store test");
        return;
    };
    let store = storage(&db).await;
    assert_eq!(store.settings_version().await.unwrap(), 0);

    let token = SettingAddress::platform("events.auth_token");
    let kind = SettingAddress::service("call-manager", "http.bind_address");
    let node = SettingAddress::node("call-manager", "cm-2", "http.bind_address");
    let first = store
        .save_settings_change(&change(
            vec![
                (
                    token.clone(),
                    Some(SettingValue::Secret(json!("s3cret-token"))),
                ),
                (
                    kind.clone(),
                    Some(SettingValue::Value(json!("0.0.0.0:8081"))),
                ),
                (
                    node.clone(),
                    Some(SettingValue::Value(json!("10.0.0.2:8081"))),
                ),
            ],
            "alice",
        ))
        .await
        .unwrap();
    assert_eq!(first.entries.len(), 3);
    assert_eq!(first.actor, "alice");
    assert_eq!(first.request_id.as_deref(), Some("req-1"));
    assert_eq!(store.settings_version().await.unwrap(), first.id);

    // The secret is sealed at rest, opened on asking, and left sealed
    // otherwise.
    let raw: Option<String> =
        sqlx::query_scalar("SELECT sealed FROM settings WHERE key = 'events.auth_token'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    let raw = raw.unwrap();
    assert!(!raw.contains("s3cret-token"), "{raw}");
    let rows = store.list_settings(false).await.unwrap();
    assert_eq!(rows.len(), 3);
    let kept = rows.iter().find(|r| r.address == token).unwrap();
    assert_eq!(kept.value, SettingValue::Sealed);
    assert_eq!(kept.version, first.id);
    assert_eq!(kept.updated_by, "alice");
    let opened = store.list_settings(true).await.unwrap();
    let kept = opened.iter().find(|r| r.address == token).unwrap();
    assert_eq!(kept.value, SettingValue::Secret(json!("s3cret-token")));
    // And never in the history.
    let history: Vec<Option<serde_json::Value>> = sqlx::query_scalar(
        "SELECT new_value FROM settings_history WHERE key = 'events.auth_token'",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(history, vec![None]);
    let secret_entry = first.entries.iter().find(|e| e.address == token).unwrap();
    assert!(secret_entry.secret && secret_entry.new_set && !secret_entry.old_set);

    // A second change: a value replaced, one removed, the secret given as a
    // reference. One version for all of it, the old values kept.
    let second = store
        .save_settings_change(&change(
            vec![
                (
                    kind.clone(),
                    Some(SettingValue::Value(json!("0.0.0.0:9081"))),
                ),
                (node.clone(), None),
                (
                    token.clone(),
                    Some(SettingValue::Reference(
                        "gcp-sm://projects/p/secrets/events-token".into(),
                    )),
                ),
            ],
            "bob",
        ))
        .await
        .unwrap();
    assert!(second.id > first.id);
    let rows = store.list_settings(false).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.version == second.id));
    let reference = rows.iter().find(|r| r.address == token).unwrap();
    assert_eq!(
        reference.value,
        SettingValue::Reference("gcp-sm://projects/p/secrets/events-token".into())
    );
    let replaced = second.entries.iter().find(|e| e.address == kind).unwrap();
    assert_eq!(replaced.old_value, Some(json!("0.0.0.0:8081")));
    assert_eq!(replaced.new_value, Some(json!("0.0.0.0:9081")));
    let removed = second.entries.iter().find(|e| e.address == node).unwrap();
    assert!(removed.old_set && !removed.new_set);
    assert_eq!(removed.old_value, Some(json!("10.0.0.2:8081")));
    assert_eq!(removed.new_value, None);

    // A removal alone still raises the version.
    let third = store
        .save_settings_change(&change(vec![(kind.clone(), None)], "carol"))
        .await
        .unwrap();
    assert_eq!(store.settings_version().await.unwrap(), third.id);

    // History, newest first, paged by change.
    assert_eq!(store.count_settings_changes().await.unwrap(), 3);
    let page = store.list_settings_changes(None, 2).await.unwrap();
    assert_eq!(
        page.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![third.id, second.id]
    );
    let rest = store
        .list_settings_changes(Some(second.id), 2)
        .await
        .unwrap();
    assert_eq!(
        rest.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![first.id]
    );
    assert_eq!(rest[0].entries.len(), 3);
    assert!(store
        .get_settings_change(9_999_999)
        .await
        .unwrap()
        .is_none());

    // A layer's names are checked by the database too.
    let wrong = sqlx::query(
        "INSERT INTO settings (layer, target, service, key, value, version, updated_by)
         VALUES ('platform', 'cm-1', '', 'a.b', '1', 1, 'x')",
    )
    .execute(store.pool())
    .await;
    assert!(wrong.is_err());

    // Re-encryption reaches the sealed column.
    let mut bad = change(
        vec![(token.clone(), Some(SettingValue::Secret(json!("again"))))],
        "dave",
    );
    store.save_settings_change(&bad).await.unwrap();
    let report = store.reencrypt_secrets().await.unwrap();
    assert!(
        report
            .by_column
            .iter()
            .any(|(name, _)| name == "settings.sealed"),
        "{:?}",
        report.by_column
    );
    bad.writes[0].value = Some(SettingValue::Sealed);
    assert!(store.save_settings_change(&bad).await.is_err());
    db.drop_db().await;
}

#[tokio::test]
async fn known_nodes_are_the_platforms_own() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the known nodes test");
        return;
    };
    let store = storage(&db).await;
    for (site, id, kind) in [
        ("", "cm-1", "call_manager"),
        ("", "sbc-1", "sbc"),
        ("site-a", "cm-9", "call_manager"),
    ] {
        sqlx::query(
            "INSERT INTO service_instances (site_id, id, kind, host, version, first_seen,
                                            last_seen, up, stopped, last)
             VALUES ($1, $2, $3, 'h', '1', now(), now(), true, false, '{}')",
        )
        .bind(site)
        .bind(id)
        .bind(kind)
        .execute(store.pool())
        .await
        .unwrap();
    }
    assert_eq!(
        store.known_nodes().await.unwrap(),
        vec![
            ("cm-1".to_string(), "call_manager".to_string()),
            ("sbc-1".to_string(), "sbc".to_string())
        ]
    );
    db.drop_db().await;
}

/// An import (C2b): its change, its record, and its conflicts in one
/// transaction; an import made once is not made twice; a value seen
/// again is added to the key's open conflict; a secret's never kept;
/// settling closes it.
#[tokio::test]
async fn an_import_is_kept_with_its_conflicts_and_made_once() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the settings import test");
        return;
    };
    let store = storage(&db).await;
    let url = SettingAddress::platform("events.server_url");
    let token = SettingAddress::platform("events.auth_token");
    let seen = |source: &str, value: Option<serde_json::Value>| ConflictSeen {
        source: source.into(),
        node: Some("cm-2".into()),
        value,
    };
    let import = |once: Option<&str>, value: &str| NewSettingsImport {
        source: "config_settings".into(),
        kind: None,
        node: None,
        once: once.map(str::to_string),
        change: Some(change(
            vec![(url.clone(), Some(SettingValue::Value(json!("http://a"))))],
            "upgrade",
        )),
        conflicts: vec![
            NewSettingsConflict {
                address: url.clone(),
                secret: false,
                kept: Some(json!("http://a")),
                seen: seen("cm-2's file", Some(json!(value))),
            },
            NewSettingsConflict {
                address: token.clone(),
                secret: true,
                kept: Some(json!("never kept")),
                seen: seen("cm-2's file", Some(json!("never kept either"))),
            },
        ],
        report: json!({"skipped": []}),
        actor: "upgrade".into(),
    };
    let first = store
        .save_settings_import(&import(Some("config_settings"), "http://b"))
        .await
        .unwrap()
        .expect("saved");
    let change = first.change.expect("a change");
    assert_eq!(change.actor, "upgrade");
    assert_eq!(store.settings_version().await.unwrap(), change.id);
    assert_eq!(first.conflicts.len(), 2);
    assert!(store.settings_import_done("config_settings").await.unwrap());
    // Once is once: nothing saved, nothing written.
    assert!(store
        .save_settings_import(&import(Some("config_settings"), "http://c"))
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.settings_version().await.unwrap(), change.id);
    // Another import adds what it saw to the open conflicts, once each.
    let second = store
        .save_settings_import(&import(None, "http://c"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.conflicts, first.conflicts);
    store
        .save_settings_import(&import(None, "http://c"))
        .await
        .unwrap()
        .unwrap();
    let open = store.list_settings_conflicts(true).await.unwrap();
    assert_eq!(open.len(), 2);
    let on_url = open.iter().find(|c| c.address == url).unwrap();
    assert_eq!(on_url.kept, Some(json!("http://a")));
    let values: Vec<_> = on_url.seen.iter().map(|s| s.value.clone()).collect();
    assert_eq!(
        values,
        vec![Some(json!("http://b")), Some(json!("http://c"))]
    );
    let on_token = open.iter().find(|c| c.address == token).unwrap();
    assert!(on_token.secret);
    assert_eq!(on_token.kept, None);
    assert!(on_token.seen.iter().all(|s| s.value.is_none()));
    let raw: String = sqlx::query_scalar("SELECT seen::text FROM settings_conflicts WHERE secret")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert!(!raw.contains("never kept"), "{raw}");

    // Settled: closed, by whom and how; a second settle finds nothing.
    let settled = store
        .settle_settings_conflict(on_url.id, "ops", "keep", None)
        .await
        .unwrap()
        .unwrap();
    assert!(!settled.open);
    assert_eq!(settled.settled_by.as_deref(), Some("ops"));
    assert_eq!(settled.resolution.as_deref(), Some("keep"));
    assert!(store
        .settle_settings_conflict(on_url.id, "ops", "keep", None)
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.list_settings_conflicts(true).await.unwrap().len(), 1);
    assert_eq!(store.list_settings_conflicts(false).await.unwrap().len(), 2);
    // A new disagreement on a settled key opens a new conflict.
    let third = store
        .save_settings_import(&import(None, "http://d"))
        .await
        .unwrap()
        .unwrap();
    assert_ne!(third.conflicts[0], on_url.id);
    // An import that writes nothing keeps its record and no change.
    let quiet = store
        .save_settings_import(&NewSettingsImport {
            change: None,
            conflicts: Vec::new(),
            ..import(None, "x")
        })
        .await
        .unwrap()
        .unwrap();
    assert!(quiet.change.is_none());
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings_imports")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(n, 5);
}
