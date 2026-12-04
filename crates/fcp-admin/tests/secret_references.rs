//! A binary on secret references only (`docs/KEY_MANAGEMENT.md` K5),
//! against the AWS Secrets Manager stand-in:
//! - the admin starts with its database URL from an environment variable,
//!   its API token as a literal in its file and the conference join secret
//!   through a `${NAME}`, each naming a secret, none holding one; the token
//!   the manager held is the one the API takes;
//! - `--check-config` fetches them and prints none of them;
//! - a variable naming a secret that is not there stops the binary, and
//!   `--check-config`, naming the variable and the reference; a literal
//!   naming one names its key.

use fcp_testkit::key_managers::{KeyOp, StandInAws};
use fcp_testkit::smoke::{self, free_port};
use fcp_testkit::{Service, TestDatabase};

const BIN: &str = env!("CARGO_BIN_EXE_fcp-admin");
const TOKEN: &str = "k5-api-token-from-secrets-manager";
const JOIN: &str = "k5-join-secret-from-secrets-manager";

fn config(http: u16, dir: &str, auth_token: &str) -> String {
    format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "k5-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{auth_token}"

[conference]
join_secret = "${{FCP_K5_JOIN}}"

[logging]
level = "info"
format = "compact"
"#
    )
}

/// What `fcp-admin --check-config` says under an environment.
fn check(config: &str, env: &[(String, String)]) -> (i32, String, String) {
    let file = smoke::temp_dir();
    let path = file.path().join("fcp-admin.toml");
    std::fs::write(&path, config).unwrap();
    let out = std::process::Command::new(BIN)
        .args(["--check-config", "--config"])
        .arg(&path)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_admin_starts_on_references_and_refuses_a_missing_one() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let aws = StandInAws::start().await.unwrap();
    let (id, secret) = aws.credentials_for("fcp-admin");
    let db_arn = aws.put_secret("fcp/db", db.url());
    let admin_arn = aws.put_secret(
        "fcp/admin",
        &format!(r#"{{"api_token":"{TOKEN}","join_secret":"{JOIN}"}}"#),
    );
    for arn in [&db_arn, &admin_arn] {
        aws.grant("fcp-admin", arn, &[KeyOp::Access]);
    }
    let mut env: Vec<(String, String)> = vec![
        ("AWS_ACCESS_KEY_ID".into(), id),
        ("AWS_SECRET_ACCESS_KEY".into(), secret),
        ("AWS_REGION".into(), aws.region().into()),
        ("AWS_ENDPOINT_URL_SECRETS_MANAGER".into(), aws.url().into()),
        ("FCP_ADMIN_DATABASE_URL".into(), "aws-sm://fcp/db".into()),
        (
            "FCP_K5_JOIN".into(),
            "aws-sm://fcp/admin#join_secret".into(),
        ),
    ];
    let dir = smoke::temp_dir();
    let dir = smoke::toml_path(dir.path());
    let http = free_port();
    let on_references = config(http, &dir, "aws-sm://fcp/admin#api_token");

    // --check-config fetches every reference and shows none of the secrets.
    let (code, stdout, stderr) = check(&on_references, &env);
    assert_eq!(code, 0, "{stdout}\n{stderr}");
    assert!(
        stderr.contains("FCP_ADMIN_DATABASE_URL") && stderr.contains("FCP_K5_JOIN"),
        "the variables read from a secret manager are named: {stderr}"
    );
    // (The test database's URL has no password, so it is no secret.)
    for value in [TOKEN, JOIN] {
        assert!(
            !stdout.contains(value) && !stderr.contains(value),
            "{value} printed"
        );
    }

    // The admin starts on them, and the token the manager held is the API's.
    let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let service = Service::start_with(
        "admin",
        BIN,
        &on_references,
        &smoke::loopback(http, "/api/v1/health"),
        &pairs,
    )
    .await;
    let client = reqwest::Client::new();
    let tenants = format!("http://127.0.0.1:{http}/api/v1/tenants");
    let with = |token: &str| client.get(&tenants).bearer_auth(token.to_string()).send();
    assert_eq!(
        with(TOKEN).await.unwrap().status(),
        200,
        "the manager's token"
    );
    assert_eq!(
        with("aws-sm://fcp/admin#api_token").await.unwrap().status(),
        401,
        "never the reference's text"
    );
    service.stop().await;

    // A variable naming a secret that is not there: the binary stops, and
    // --check-config refuses, naming the variable, the reference and why.
    env.retain(|(k, _)| k != "FCP_ADMIN_DATABASE_URL");
    env.push(("FCP_ADMIN_DATABASE_URL".into(), "aws-sm://fcp/gone".into()));
    let (code, _, stderr) = check(&on_references, &env);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("FCP_ADMIN_DATABASE_URL is aws-sm://fcp/gone"),
        "{stderr}"
    );
    assert!(stderr.contains("ResourceNotFoundException"), "{stderr}");
    let out = tokio::process::Command::new(BIN)
        .args(["--config", "/nonexistent-is-never-read.toml"])
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .output()
        .await
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("FCP_ADMIN_DATABASE_URL is aws-sm://fcp/gone"),
        "{stderr}"
    );

    // A literal naming one is refused by its key.
    env.retain(|(k, _)| k != "FCP_ADMIN_DATABASE_URL");
    let (code, _, stderr) = check(&config(http, &dir, "aws-sm://fcp/admin#missing"), &env);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("api.auth_token is aws-sm://fcp/admin#missing"),
        "{stderr}"
    );
    assert!(stderr.contains("no key \"missing\""), "{stderr}");

    db.drop_db().await;
}

/// Compose's shape (`docs/KEY_MANAGEMENT.md` K6): a secret as part of a
/// longer value, as `postgresql://fcp:$${FCP_DATABASE_PASSWORD}@postgres/fcp`
/// arrives, the part read from its manager before the `${NAME}` is expanded;
/// a `${NAME}` nothing sets refused naming both variables; and the
/// `secrets` service's `--secret-to-file`, writing Postgres's password from
/// a reference, read-only, again on a second run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_inside_a_longer_value_and_written_for_postgres() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let aws = StandInAws::start().await.unwrap();
    let (id, secret) = aws.credentials_for("fcp-admin");
    let (base, name) = db.url().rsplit_once('/').expect("a database in the url");
    let name_arn = aws.put_secret("fcp/database-name", name);
    let pg_arn = aws.put_secret("fcp/postgres-password", "pg-from-the-manager");
    for arn in [&name_arn, &pg_arn] {
        aws.grant("fcp-admin", arn, &[KeyOp::Access]);
    }
    let cloud: Vec<(String, String)> = vec![
        ("AWS_ACCESS_KEY_ID".into(), id),
        ("AWS_SECRET_ACCESS_KEY".into(), secret),
        ("AWS_REGION".into(), aws.region().into()),
        ("AWS_ENDPOINT_URL_SECRETS_MANAGER".into(), aws.url().into()),
    ];
    let dir = smoke::temp_dir();
    let dir_s = smoke::toml_path(dir.path());
    let http = free_port();
    let toml = config(http, &dir_s, TOKEN);
    let with = |extra: &[(&str, String)]| {
        let mut env = cloud.clone();
        env.push(("FCP_K5_JOIN".into(), JOIN.into()));
        env.extend(extra.iter().map(|(k, v)| (k.to_string(), v.clone())));
        env
    };

    // The URL's part read, then expanded into it.
    let env = with(&[
        ("FCP_K6_DATABASE", "aws-sm://fcp/database-name".into()),
        (
            "FCP_ADMIN_DATABASE_URL",
            format!("{base}/${{FCP_K6_DATABASE}}"),
        ),
    ]);
    let (code, stdout, stderr) = check(&toml, &env);
    assert_eq!(code, 0, "{stdout}\n{stderr}");
    // After the credentials, which --check-config masks when there are any.
    let host = base.rsplit_once('@').map_or(base, |(_, h)| h);
    assert!(
        stdout
            .lines()
            .any(|l| l.starts_with("database_url = ") && l.ends_with(&format!("{host}/{name}\""))),
        "the URL with its part from the manager: {stdout}"
    );
    let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let service = Service::start_with(
        "admin",
        BIN,
        &toml,
        &smoke::loopback(http, "/api/v1/health"),
        &pairs,
    )
    .await;
    service.stop().await;

    // A ${NAME} nothing sets: refused, naming both.
    let env = with(&[(
        "FCP_ADMIN_DATABASE_URL",
        format!("{base}/${{FCP_K6_NEVER_SET}}"),
    )]);
    let (code, _, stderr) = check(&toml, &env);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("FCP_ADMIN_DATABASE_URL") && stderr.contains("FCP_K6_NEVER_SET"),
        "{stderr}"
    );

    // The secrets service: the reference written as its value, read-only,
    // and written again over its own read-only file.
    let file = dir.path().join("run").join("postgres-password");
    let spec = format!("POSTGRES_PASSWORD={}", file.display());
    for _ in 0..2 {
        let out = std::process::Command::new(BIN)
            .args(["--secret-to-file", &spec])
            .envs(cloud.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .env("POSTGRES_PASSWORD", "aws-sm://fcp/postgres-password")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "pg-from-the-manager"
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o444
        );
    }
    let out = std::process::Command::new(BIN)
        .args(["--secret-to-file", "FCP_K6_NOT_SET=/tmp/never-written"])
        .env_remove("FCP_K6_NOT_SET")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("FCP_K6_NOT_SET is not set"));

    db.drop_db().await;
}
