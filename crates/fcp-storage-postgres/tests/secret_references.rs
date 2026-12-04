//! Secrets named in a secret manager (`docs/KEY_MANAGEMENT.md` K5), through
//! the clients a binary installs (`fcp_crypto::secrets`) against the key
//! managers' stand-ins: Google's Secret Manager on Application Default
//! Credentials (the metadata server at `GCE_METADATA_HOST`), AWS Secrets
//! Manager on its credential chain.
//!
//! For each cloud:
//! - a reference reads the secret, a version or one key of a JSON secret;
//! - the environment's references are replaced, `*_FILE` ones left for the
//!   file's reader, which reads them instead of a file (the master key);
//! - a TOML literal is resolved by `parse_toml`, a `*_file` key left alone;
//! - a manager that does not answer is waited for, a refusal fails at once
//!   naming the label and the reference.
//!
//! The environment is the process's, so the two clouds take turns. No
//! database is needed.

use fcp_core::secrets::{read_file_or_secret, resolve_environment, resolve_value};
use fcp_crypto::secrets::CloudSecrets;
use fcp_crypto::EncryptionSettings;
use fcp_testkit::key_managers::{KeyOp, StandInAws, StandInGcp, VersionState};
use std::time::{Duration, Instant};

const MASTER_KEY: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";

/// The environment is shared; one cloud at a time.
static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The process's fetcher, with a short wait for a manager that does not
/// answer (60 s in a binary).
fn install() {
    fcp_core::secrets::set_fetcher(Box::new(CloudSecrets::with_wait(Duration::from_secs(10))));
}

/// Off a runtime worker: the fetcher blocks while it fetches.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.unwrap()
}

fn master_key_from_env() -> anyhow::Result<EncryptionSettings> {
    std::env::set_var("FCP_ENCRYPTION_PROVIDER", "local");
    std::env::remove_var("FCP_MASTER_KEY");
    let settings = EncryptionSettings::from_env();
    std::env::remove_var("FCP_ENCRYPTION_PROVIDER");
    std::env::remove_var("FCP_MASTER_KEY_FILE");
    Ok(settings?)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn references_read_secret_manager() {
    if let Some(home) = std::env::var_os("HOME") {
        let adc =
            std::path::Path::new(&home).join(".config/gcloud/application_default_credentials.json");
        if adc.exists() {
            eprintln!(
                "{} exists and Application Default Credentials would use it before the \
                 metadata server; skipping the Secret Manager test",
                adc.display()
            );
            return;
        }
    }
    let _env = ENV.lock().await;
    install();
    let sa = "fcp-node@proj-s.iam.gserviceaccount.com";
    let gcp = StandInGcp::start().await.unwrap();
    gcp.put_secret("proj-s", "api-token", b"first-token");
    gcp.put_secret("proj-s", "api-token", b"second-token");
    gcp.put_secret("proj-s", "master-key", MASTER_KEY.as_bytes());
    gcp.put_secret("proj-s", "binary", &[0xff, 0x00, 0xfe]);
    gcp.put_secret("proj-s", "not-granted", b"nobody");
    for s in ["api-token", "master-key", "binary"] {
        gcp.grant(
            sa,
            &format!("projects/proj-s/secrets/{s}"),
            &[KeyOp::Access],
        );
    }
    gcp.set_default_account(sa, true);
    std::env::remove_var("GOOGLE_APPLICATION_CREDENTIALS");
    std::env::set_var("GCE_METADATA_HOST", gcp.metadata_host());
    std::env::set_var("FCP_GCP_SECRET_MANAGER_ENDPOINT", gcp.url());
    let token = "gcp-sm://projects/proj-s/secrets/api-token";

    // The latest version, a named one, and the latest enabled one.
    assert_eq!(
        blocking(move || resolve_value("T", token)).await.unwrap(),
        "second-token"
    );
    let first = format!("{token}/versions/1");
    assert_eq!(
        blocking(move || resolve_value("T", &first)).await.unwrap(),
        "first-token"
    );
    gcp.set_secret_version("proj-s", "api-token", 2, VersionState::Disabled);
    assert_eq!(
        blocking(move || resolve_value("T", token)).await.unwrap(),
        "first-token"
    );
    gcp.set_secret_version("proj-s", "api-token", 2, VersionState::Enabled);
    assert_eq!(
        resolve_value("T", "plain").unwrap(),
        "plain",
        "a value that is no reference is itself"
    );

    // The environment: references replaced, together; *_FILE left for the
    // file's reader, which fetches the master key in place of a file.
    std::env::set_var("FCP_K5_TOKEN", token);
    std::env::set_var("FCP_K5_PLAIN", "as written");
    std::env::set_var(
        "FCP_MASTER_KEY_FILE",
        "gcp-sm://projects/proj-s/secrets/master-key",
    );
    let names = blocking(resolve_environment).await.unwrap();
    assert!(names.contains(&"FCP_K5_TOKEN".to_string()), "{names:?}");
    assert!(!names.iter().any(|n| n.ends_with("_FILE")), "{names:?}");
    assert_eq!(std::env::var("FCP_K5_TOKEN").unwrap(), "second-token");
    assert_eq!(std::env::var("FCP_K5_PLAIN").unwrap(), "as written");
    assert_eq!(
        std::env::var("FCP_MASTER_KEY_FILE").unwrap(),
        "gcp-sm://projects/proj-s/secrets/master-key"
    );
    let settings = blocking(master_key_from_env)
        .await
        .expect("the master key from Secret Manager");
    assert!(
        matches!(settings, EncryptionSettings::Local { .. }),
        "{settings:?}"
    );
    std::env::remove_var("FCP_K5_TOKEN");
    std::env::remove_var("FCP_K5_PLAIN");

    // TOML: a literal and a ${NAME} that names one are resolved; a *_file
    // key is the file reader's.
    std::env::set_var("FCP_K5_REF", token);
    let toml = format!(
        "[api]\nauth_token = \"{token}/versions/1\"\nother = \"${{FCP_K5_REF}}\"\n\
         [push]\nkey_file = \"gcp-sm://projects/proj-s/secrets/binary\"\n"
    );
    let parsed: serde_json::Value = blocking(move || fcp_core::config::parse_toml(&toml))
        .await
        .unwrap();
    assert_eq!(parsed["api"]["auth_token"].as_str(), Some("first-token"));
    assert_eq!(parsed["api"]["other"].as_str(), Some("second-token"));
    assert_eq!(
        parsed["push"]["key_file"].as_str(),
        Some("gcp-sm://projects/proj-s/secrets/binary")
    );
    assert_eq!(
        blocking(|| read_file_or_secret("gcp-sm://projects/proj-s/secrets/binary"))
            .await
            .unwrap(),
        vec![0xff, 0x00, 0xfe],
        "a file secret is bytes"
    );
    std::env::remove_var("FCP_K5_REF");

    // Text is required where text is read.
    let e = blocking(|| resolve_value("FCP_K5_BIN", "gcp-sm://projects/proj-s/secrets/binary"))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("not text"), "{e:#}");

    // A refusal fails at once, naming the variable and the reference.
    let started = Instant::now();
    let e = blocking(|| {
        resolve_value(
            "FCP_K5_DENIED",
            "gcp-sm://projects/proj-s/secrets/not-granted",
        )
    })
    .await
    .unwrap_err();
    let shown = format!("{e:#}");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "refused at once"
    );
    assert!(shown.contains("FCP_K5_DENIED"), "{shown}");
    assert!(
        shown.contains("gcp-sm://projects/proj-s/secrets/not-granted"),
        "{shown}"
    );
    assert!(shown.contains("denied"), "{shown}");
    let e =
        blocking(|| resolve_value("FCP_K5_GONE", "gcp-sm://projects/proj-s/secrets/never-made"))
            .await
            .unwrap_err();
    assert!(format!("{e:#}").contains("FCP_K5_GONE"), "{e:#}");

    // A manager that does not answer is waited for, up to the wait.
    gcp.unavailable(2);
    assert_eq!(
        blocking(move || resolve_value("T", token)).await.unwrap(),
        "second-token"
    );
    gcp.unavailable(1_000);
    let started = Instant::now();
    let e = blocking(move || resolve_value("FCP_K5_DOWN", token))
        .await
        .unwrap_err();
    assert!(started.elapsed() >= Duration::from_secs(10), "waited out");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "and no longer: an attempt is bounded by the wait"
    );
    assert!(format!("{e:#}").contains("FCP_K5_DOWN"), "{e:#}");
    gcp.unavailable(0);

    for v in ["GCE_METADATA_HOST", "FCP_GCP_SECRET_MANAGER_ENDPOINT"] {
        std::env::remove_var(v);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn references_read_secrets_manager() {
    let _env = ENV.lock().await;
    install();
    let aws = StandInAws::start().await.unwrap();
    let (id, secret) = aws.credentials_for("fcp-node");
    let token = aws.put_secret("fcp/api-token", "aws-token");
    let db = aws.put_secret("fcp/db", r#"{"password":"pg-pw","port":5432}"#);
    let binary = aws.put_secret_binary("fcp/binary", &[0xff, 0x01]);
    aws.put_secret("fcp/not-granted", "nobody");
    for arn in [&token, &db, &binary] {
        aws.grant("fcp-node", arn, &[KeyOp::Access]);
    }
    std::env::set_var("AWS_ACCESS_KEY_ID", &id);
    std::env::set_var("AWS_SECRET_ACCESS_KEY", &secret);
    std::env::set_var("AWS_REGION", aws.region());
    std::env::set_var("AWS_ENDPOINT_URL_SECRETS_MANAGER", aws.url());
    std::env::remove_var("AWS_SESSION_TOKEN");
    std::env::remove_var("AWS_PROFILE");

    // By name and ARN; one key of a JSON secret, a number as its JSON.
    assert_eq!(
        blocking(|| resolve_value("T", "aws-sm://fcp/api-token"))
            .await
            .unwrap(),
        "aws-token"
    );
    let by_arn = format!("aws-sm://{token}");
    assert_eq!(
        blocking(move || resolve_value("T", &by_arn)).await.unwrap(),
        "aws-token"
    );
    assert_eq!(
        blocking(|| resolve_value("T", "aws-sm://fcp/db#password"))
            .await
            .unwrap(),
        "pg-pw"
    );
    assert_eq!(
        blocking(|| resolve_value("T", "aws-sm://fcp/db#port"))
            .await
            .unwrap(),
        "5432"
    );
    let e = blocking(|| resolve_value("FCP_K5_KEY", "aws-sm://fcp/db#user"))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("no key \"user\""), "{e:#}");
    let e = blocking(|| resolve_value("FCP_K5_KEY", "aws-sm://fcp/api-token#user"))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("not JSON"), "{e:#}");

    // A rotated secret is read as it is now.
    aws.put_secret("fcp/api-token", "rotated-token");
    assert_eq!(
        blocking(|| resolve_value("T", "aws-sm://fcp/api-token"))
            .await
            .unwrap(),
        "rotated-token"
    );

    // The environment, and a binary secret as a file's bytes.
    std::env::set_var("FCP_K5_DB_PASSWORD", "aws-sm://fcp/db#password");
    std::env::set_var("FCP_K5_KEY_FILE", "aws-sm://fcp/binary");
    blocking(resolve_environment).await.unwrap();
    assert_eq!(std::env::var("FCP_K5_DB_PASSWORD").unwrap(), "pg-pw");
    assert_eq!(
        std::env::var("FCP_K5_KEY_FILE").unwrap(),
        "aws-sm://fcp/binary"
    );
    assert_eq!(
        blocking(|| read_file_or_secret("aws-sm://fcp/binary"))
            .await
            .unwrap(),
        vec![0xff, 0x01]
    );
    std::env::remove_var("FCP_K5_DB_PASSWORD");
    std::env::remove_var("FCP_K5_KEY_FILE");

    // Refused at once, naming the variable, the reference and AWS's words.
    let started = Instant::now();
    let e = blocking(|| resolve_value("FCP_K5_DENIED", "aws-sm://fcp/not-granted"))
        .await
        .unwrap_err();
    let shown = format!("{e:#}");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "refused at once: {shown}"
    );
    assert!(
        shown.contains("FCP_K5_DENIED") && shown.contains("aws-sm://fcp/not-granted"),
        "{shown}"
    );
    assert!(shown.contains("AccessDeniedException"), "{shown}");
    let e = blocking(|| resolve_value("FCP_K5_GONE", "aws-sm://fcp/never-made"))
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("ResourceNotFoundException"),
        "{e:#}"
    );

    // Throttled past the SDK's own retries, then answered.
    aws.throttle(5);
    assert_eq!(
        blocking(|| resolve_value("T", "aws-sm://fcp/api-token"))
            .await
            .unwrap(),
        "rotated-token"
    );

    for v in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_REGION",
        "AWS_ENDPOINT_URL_SECRETS_MANAGER",
    ] {
        std::env::remove_var(v);
    }
}
