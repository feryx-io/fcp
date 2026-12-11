//! Settings in and out of the store from the command line
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.7, §2.8, C2b), against a real
//! database:
//! - the old configuration store is gone once the admin has started
//!   (v0.25.783);
//! - `--import-settings` takes a service's file through the API's checks
//!   (refusing what they refuse), `--export-settings` writes the whole
//!   store as TOML, secrets left out unless asked for, and
//!   `--reset-setting` removes a row as a change, all while the admin is
//!   down.

use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Service, TestDatabase};
use serde_json::{json, Value};
use std::path::Path;

const BIN: &str = env!("CARGO_BIN_EXE_fcp-admin");
const TOKEN: &str = "settings-cli-admin-token";
const MASTER_KEY: &str = "RvpwzEWzwrqXsi3XPdwBUDdW3ziocOEPdK/ihDuXxGk=";
const ENV: &[(&str, &str)] = &[
    ("FCP_ENCRYPTION_PROVIDER", "local"),
    ("FCP_MASTER_KEY", MASTER_KEY),
];

fn config(http: u16, dir: &Path, db: &str) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "settings-cli-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{TOKEN}"

[storage]
database_url = "{db}"

[logging]
level = "info"
format = "compact"
"#,
        dir = smoke::toml_path(dir),
    )
}

/// Run `fcp-admin --config <file> <args>`: exit code, stdout, stderr.
fn cli(config: &Path, args: &[&str]) -> (i32, String, String) {
    let out = std::process::Command::new(BIN)
        .arg("--config")
        .arg(config)
        .args(args)
        .envs(ENV.iter().copied())
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

async fn get(http: u16, path: &str) -> Value {
    reqwest::Client::new()
        .get(loopback(http, path))
        .bearer_auth(TOKEN)
        .send()
        .await
        .expect("the admin answers")
        .json()
        .await
        .unwrap_or(Value::Null)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_are_imported_exported_and_reset_from_the_command_line() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let dir = smoke::temp_dir();
    let http = free_port();
    let file = dir.path().join("fcp-admin.toml");
    std::fs::write(&file, config(http, dir.path(), db.url())).unwrap();
    let health = loopback(http, "/api/v1/health");

    // The first start makes the schema, without the old configuration
    // store.
    let admin = Service::start_with(
        "admin",
        BIN,
        &std::fs::read_to_string(&file).unwrap(),
        &health,
        ENV,
    )
    .await;
    admin.stop().await;
    let mut conn = <sqlx::PgConnection as sqlx::Connection>::connect(db.url())
        .await
        .unwrap();
    for table in ["config_settings", "config_audit_log"] {
        let there: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
            .bind(table)
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(there, None, "{table}");
    }
    let imports = || sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM settings_imports");

    // A service's file, while the admin is down: what differs from the
    // default, a secret sealed, the bootstrap key left out.
    let cm = dir.path().join("cm-1.toml");
    std::fs::write(
        &cm,
        r#"
[storage]
database_url = "postgres://elsewhere/fcp"
[http]
bind_address = "127.0.0.1:8091"
api_token = "s3cret-cli-token"
[events]
server_url = "http://events:8090/ingest"
"#,
    )
    .unwrap();
    let (code, out, err) = cli(
        &file,
        &[
            "--import-settings",
            cm.to_str().unwrap(),
            "--service",
            "call-manager",
            "--node",
            "cm-1",
        ],
    );
    assert_eq!(code, 0, "{out}\n{err}");
    let report: Value = serde_json::from_str(&out).expect(&out);
    assert!(report["change"]["id"].is_number(), "{report}");
    assert!(!out.contains("s3cret-cli-token"), "{out}");
    assert!(
        report["skipped"]
            .to_string()
            .contains("storage.database_url"),
        "{report}"
    );
    // Refused as the API refuses: a value of the wrong type, nothing saved.
    let bad = dir.path().join("bad.toml");
    std::fs::write(&bad, "[http]\nbind_address = 8091\n").unwrap();
    let (code, _, err) = cli(
        &file,
        &[
            "--import-settings",
            bad.to_str().unwrap(),
            "--service",
            "call-manager",
        ],
    );
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("http.bind_address"), "{err}");

    // Exported: to a file only its owner reads, the secret left out and
    // named, then with it.
    let export = dir.path().join("settings.toml");
    let (code, _, err) = cli(&file, &["--export-settings", export.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(&export).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&export).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    }
    assert!(text.contains("[node.call-manager.cm-1.http]"), "{text}");
    assert!(text.contains("http://events:8090/ingest"), "{text}");
    assert!(!text.contains("s3cret-cli-token"), "{text}");
    assert!(text.contains("call-manager:http.api_token"), "{text}");
    let (code, with, err) = cli(&file, &["--export-settings", "--include-secrets"]);
    assert_eq!(code, 0, "{err}");
    assert!(with.contains("s3cret-cli-token"), "{with}");
    // Taken back: nothing to change.
    let again = dir.path().join("again.toml");
    std::fs::write(&again, &with).unwrap();
    let (code, out, err) = cli(
        &file,
        &["--import-settings", again.to_str().unwrap(), "--dry-run"],
    );
    assert_eq!(code, 0, "{err}");
    let report: Value = serde_json::from_str(&out).expect(&out);
    assert_eq!(report["writes"], json!([]), "{report}");

    // Reset: a node's value and the platform's, each a change; a key not
    // set says so.
    let (code, out, err) = cli(
        &file,
        &["--reset-setting", "http.bind_address", "--node", "cm-1"],
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("node cm-1 (call-manager):http.bind_address"),
        "{out}"
    );
    let (code, _, err) = cli(&file, &["--reset-setting", "events.server_url"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = cli(&file, &["--reset-setting", "events.server_url"]);
    assert_ne!(code, 0);
    assert!(err.contains("not set"), "{err}");

    // The history has every change, by who made it.
    let admin = Service::start_with(
        "admin",
        BIN,
        &std::fs::read_to_string(&file).unwrap(),
        &health,
        ENV,
    )
    .await;
    let history = get(http, "/api/v1/system/settings/history").await;
    let actors: Vec<&str> = history["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["actor"].as_str().unwrap())
        .collect();
    assert_eq!(
        actors,
        vec![
            "fcp-admin --reset-setting",
            "fcp-admin --reset-setting",
            "fcp-admin --import-settings",
        ],
        "{history}"
    );
    admin.stop().await;
    assert_eq!(imports().fetch_one(&mut conn).await.unwrap(), 1);
    drop(conn);
    db.drop_db().await;
}
