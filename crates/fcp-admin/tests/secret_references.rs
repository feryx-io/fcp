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
