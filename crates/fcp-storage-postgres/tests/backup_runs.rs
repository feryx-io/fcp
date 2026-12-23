//! Backup runs swept after a year (`docs/DEEP_TESTING_2.md` D6a, the
//! owner's answer): every finished run older than the window goes, but a
//! destination's last good run of each kind stays, however old, because it
//! says when the destination last succeeded. Gated on
//! `FCP_TEST_DATABASE_URL`.

use fcp_core::backup::{BackupStore, RUNS_KEPT};
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use sqlx::{Connection, PgConnection};

#[tokio::test]
async fn runs_older_than_a_year_go_but_each_destinations_last_good_run_stays() {
    let Ok(admin_url) = std::env::var("FCP_TEST_DATABASE_URL") else {
        eprintln!("skipped: FCP_TEST_DATABASE_URL is not set");
        return;
    };
    let name = format!("fcp_test_{}", uuid::Uuid::new_v4().simple());
    let mut admin = PgConnection::connect(&admin_url).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&mut admin)
        .await
        .unwrap();
    let (base, query) = match admin_url.split_once('?') {
        Some((b, q)) => (b.to_string(), format!("?{q}")),
        None => (admin_url.clone(), String::new()),
    };
    let url = format!("{}/{name}{query}", &base[..base.rfind('/').unwrap()]);
    let pg = PostgresStorage::new(PostgresConfig::new(url))
        .await
        .unwrap();
    let pool = pg.pool().clone();

    for d in ["old", "busy"] {
        sqlx::query(
            "INSERT INTO backup_destinations (id, name, target) VALUES ($1, $1, '{}'::jsonb)",
        )
        .bind(d)
        .execute(&pool)
        .await
        .unwrap();
    }
    // (id, destination, kind, state, days ago)
    let runs = [
        // "old" has backed up nothing for two years: its last good backup
        // and its last good check stay, the older good one and the failure go.
        ("old-good-1", "old", "backup", "succeeded", 900),
        ("old-good-2", "old", "backup", "succeeded", 800),
        ("old-failed", "old", "backup", "failed", 700),
        ("old-check", "old", "check", "succeeded", 790),
        // "busy" backs up daily: what is under a year stays, what is over goes.
        ("busy-ancient", "busy", "backup", "succeeded", 400),
        ("busy-ancient-failed", "busy", "backup", "failed", 380),
        ("busy-recent-failed", "busy", "backup", "failed", 30),
        ("busy-recent", "busy", "backup", "succeeded", 1),
        // A run still going is never swept, however long ago it was asked.
        ("busy-stuck", "busy", "backup", "running", 500),
    ];
    for (id, dest, kind, state, days) in runs {
        sqlx::query(
            "INSERT INTO backup_runs (id, destination_id, kind, state, trigger, requested_at, finished_at)
             VALUES ($1, $2, $3, $4, 'schedule',
                     NOW() - make_interval(days => $5),
                     CASE WHEN $4 = 'running' THEN NULL
                          ELSE NOW() - make_interval(days => $5) + INTERVAL '5 minutes' END)",
        )
        .bind(id)
        .bind(dest)
        .bind(kind)
        .bind(state)
        .bind(days)
        .execute(&pool)
        .await
        .unwrap();
    }

    let swept = pg.sweep_backup_runs(RUNS_KEPT).await.unwrap();
    let mut left: Vec<String> = sqlx::query_scalar("SELECT id FROM backup_runs ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    left.sort();
    assert_eq!(
        left,
        [
            "busy-recent",
            "busy-recent-failed",
            "busy-stuck",
            "old-check",
            "old-good-2"
        ],
        "swept {swept}"
    );
    assert_eq!(swept, 4);
    // Swept again, nothing more goes.
    assert_eq!(pg.sweep_backup_runs(RUNS_KEPT).await.unwrap(), 0);

    drop(pg);
    drop(pool);
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
    )))
    .execute(&mut admin)
    .await
    .unwrap();
}
