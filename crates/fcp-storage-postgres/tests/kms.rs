//! The master key in a cloud KMS (`docs/KEY_MANAGEMENT.md` K1), against
//! the key managers' stand-ins and through the clients a node uses: Google's
//! Cloud KMS client on Application Default Credentials (the metadata
//! server at `GCE_METADATA_HOST`), AWS's SDK on its credential chain.
//!
//! For each cloud:
//! - a stack starts on the KMS key, and another node reads what the first
//!   sealed;
//! - the ring is unwrapped once at start, and reading values calls no KMS;
//! - rewrap moves the ring from a local key to KMS and back;
//! - a KMS that does not answer is waited for;
//! - a refusal fails at once, naming why.
//!
//! The environment is the process's, so the two clouds take turns. Gated
//! on `FCP_TEST_DATABASE_URL`; skipped with a notice when unset.

use fcp_core::EncryptionStore;
use fcp_crypto::EncryptionSettings;
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use fcp_testkit::key_managers::{KeyOp, StandInAws, StandInGcp};
use sqlx::{Connection, PgConnection};
use std::time::{Duration, Instant};

const LOCAL_KEY: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";

/// The environment is shared; one cloud at a time.
static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Db {
    admin_url: String,
    name: String,
    url: String,
}

impl Db {
    async fn new() -> Option<Self> {
        let admin_url = std::env::var("FCP_TEST_DATABASE_URL").ok()?;
        let name = format!("fcp_test_{}", uuid::Uuid::new_v4().simple());
        let mut admin = PgConnection::connect(&admin_url).await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&mut admin)
            .await
            .unwrap();
        let (base, _) = admin_url.rsplit_once('/').expect("a database in the url");
        let url = format!("{base}/{name}");
        Some(Self {
            admin_url,
            name,
            url,
        })
    }

    async fn open(&self, settings: EncryptionSettings) -> anyhow::Result<PostgresStorage> {
        PostgresStorage::new(PostgresConfig {
            connection_string: self.url.clone(),
            max_connections: 2,
            encryption: Some(settings),
            ..Default::default()
        })
        .await
    }

    async fn drop_it(self) {
        let mut admin = PgConnection::connect(&self.admin_url).await.unwrap();
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        )))
        .execute(&mut admin)
        .await;
    }
}

fn local() -> EncryptionSettings {
    EncryptionSettings::local_from_base64(LOCAL_KEY).unwrap()
}

fn count(calls: &[fcp_testkit::key_managers::KeyCall], op: &str, status: u16) -> usize {
    calls
        .iter()
        .filter(|c| c.op == op && c.status == status)
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_master_key_in_cloud_kms() {
    let Some(db) = Db::new().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the Cloud KMS test");
        return;
    };
    if let Some(home) = std::env::var_os("HOME") {
        let adc =
            std::path::Path::new(&home).join(".config/gcloud/application_default_credentials.json");
        if adc.exists() {
            eprintln!(
                "{} exists and Application Default Credentials would use it before the \
                 metadata server; skipping the Cloud KMS test",
                adc.display()
            );
            return;
        }
    }
    let _env = ENV.lock().await;
    let sa = "fcp-node@proj-a.iam.gserviceaccount.com";
    let gcp = StandInGcp::start().await.unwrap();
    let key = gcp.create_key("proj-a", "us-central1", "fcp", "kek");
    gcp.grant(sa, &key, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    gcp.set_default_account(sa, true);
    std::env::remove_var("GOOGLE_APPLICATION_CREDENTIALS");
    std::env::set_var("GCE_METADATA_HOST", gcp.metadata_host());
    std::env::remove_var("FCP_PREVIOUS_MASTER_KEY");
    std::env::remove_var("FCP_PREVIOUS_GCP_KMS_KEY");
    let on_kms = || EncryptionSettings::GcpKms {
        key: key.clone(),
        endpoint: Some(gcp.url().to_string()),
    };

    // Under a local key first: two DEKs, a secret sealed with each.
    let first_node = db.open(local()).await.expect("the local key opens");
    let a = first_node
        .seal_secret("sealed under the local key")
        .await
        .unwrap();
    first_node.rotate_encryption_key().await.unwrap();
    let b = first_node
        .seal_secret("and after a rotation")
        .await
        .unwrap();
    drop(first_node);

    // Moving to Cloud KMS: KMS alone cannot read a ring the local key wrapped.
    let refused = db
        .open(on_kms())
        .await
        .err()
        .expect("KMS alone opened a local ring");
    assert!(
        format!("{refused:#}").contains("does not match"),
        "{refused:#}"
    );

    // With the local key as the previous one, rewrap moves both keys.
    std::env::set_var("FCP_PREVIOUS_MASTER_KEY", LOCAL_KEY);
    let moving = db
        .open(on_kms())
        .await
        .expect("KMS with the previous key opens");
    let report = moving.rewrap_encryption_keys().await.unwrap();
    assert_eq!(
        (report.rewrapped, report.already_current),
        (2, 0),
        "{report:?}"
    );
    assert!(report.unreadable.is_empty(), "{report:?}");
    assert_eq!(
        moving.encryption_status().await.unwrap().kek_id.as_deref(),
        Some(format!("gcp-kms:{key}").as_str())
    );
    drop(moving);
    std::env::remove_var("FCP_PREVIOUS_MASTER_KEY");

    // A node on KMS alone: the ring unwrapped once, at start, through the
    // metadata server's token; reading values asks KMS nothing.
    gcp.clear_calls();
    let node = db
        .open(on_kms())
        .await
        .expect("KMS alone opens after the rewrap");
    assert_eq!(count(&gcp.calls(), "decrypt", 200), 2, "{:?}", gcp.calls());
    assert!(gcp.calls().iter().any(|c| c.op == "token"));
    gcp.clear_calls();
    for _ in 0..20 {
        assert_eq!(
            node.open_secret(&a).await.unwrap(),
            "sealed under the local key"
        );
        assert_eq!(node.open_secret(&b).await.unwrap(), "and after a rotation");
    }
    assert!(
        gcp.calls().is_empty(),
        "reads called KMS: {:?}",
        gcp.calls()
    );

    // A rotation on KMS makes a key with Encrypt; another node reads it.
    gcp.clear_calls();
    node.rotate_encryption_key().await.unwrap();
    let c = node
        .seal_secret("sealed under a KMS-wrapped key")
        .await
        .unwrap();
    assert_eq!(count(&gcp.calls(), "encrypt", 200), 1, "{:?}", gcp.calls());
    let other = db.open(on_kms()).await.unwrap();
    assert_eq!(
        other.open_secret(&c).await.unwrap(),
        "sealed under a KMS-wrapped key"
    );
    drop(other);

    // Cloud KMS's own rotation needs nothing: old wraps still open.
    gcp.rotate_key(&key);
    let after = db
        .open(on_kms())
        .await
        .expect("opens after KMS rotated the key");
    assert_eq!(
        after.open_secret(&a).await.unwrap(),
        "sealed under the local key"
    );
    drop(after);

    // Unavailable for a while: the node waits, then opens.
    gcp.clear_calls();
    gcp.unavailable(3);
    let waited = Instant::now();
    let patient = db.open(on_kms()).await.expect("waited for KMS");
    assert!(waited.elapsed() < Duration::from_secs(60));
    assert_eq!(count(&gcp.calls(), "decrypt", 503), 3, "{:?}", gcp.calls());
    drop(patient);

    // Refused: at once, saying why.
    gcp.revoke(sa, &key);
    let started = Instant::now();
    let e = db
        .open(on_kms())
        .await
        .err()
        .expect("opened without permission");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a refusal was retried"
    );
    assert!(format!("{e:#}").contains("useToDecrypt"), "{e:#}");
    gcp.grant(sa, &key, &[KeyOp::Encrypt, KeyOp::Decrypt]);

    // A VM made with the default scopes: a token, and KMS refuses it.
    gcp.set_default_account(sa, false);
    let e = db
        .open(on_kms())
        .await
        .err()
        .expect("opened with narrow scopes");
    assert!(
        format!("{e:#}").contains("insufficient authentication scopes"),
        "{e:#}"
    );
    gcp.set_default_account(sa, true);

    // And back to a local key the same way.
    std::env::set_var("FCP_PREVIOUS_GCP_KMS_KEY", &key);
    std::env::set_var("FCP_GCP_KMS_ENDPOINT", gcp.url());
    let back = db
        .open(local())
        .await
        .expect("local with the previous KMS key opens");
    let report = back.rewrap_encryption_keys().await.unwrap();
    assert_eq!(
        (report.rewrapped, report.already_current),
        (3, 0),
        "{report:?}"
    );
    drop(back);
    std::env::remove_var("FCP_PREVIOUS_GCP_KMS_KEY");
    std::env::remove_var("FCP_GCP_KMS_ENDPOINT");
    gcp.revoke(sa, &key);
    let home = db
        .open(local())
        .await
        .expect("the local key alone opens again");
    assert_eq!(
        home.open_secret(&c).await.unwrap(),
        "sealed under a KMS-wrapped key"
    );
    drop(home);

    std::env::remove_var("GCE_METADATA_HOST");
    db.drop_it().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_master_key_in_aws_kms() {
    let Some(db) = Db::new().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the AWS KMS test");
        return;
    };
    let _env = ENV.lock().await;
    let aws = StandInAws::start().await.unwrap();
    let arn = aws.create_key(Some("fcp-kek"));
    let (id, secret) = aws.credentials_for("fcp-node");
    aws.grant("fcp-node", &arn, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    std::env::set_var("AWS_ACCESS_KEY_ID", &id);
    std::env::set_var("AWS_SECRET_ACCESS_KEY", &secret);
    std::env::set_var("AWS_REGION", aws.region());
    std::env::set_var("AWS_ENDPOINT_URL_KMS", aws.url());
    std::env::remove_var("AWS_SESSION_TOKEN");
    std::env::remove_var("AWS_PROFILE");
    std::env::remove_var("FCP_PREVIOUS_MASTER_KEY");
    let on_kms = || EncryptionSettings::AwsKms {
        key_id: "alias/fcp-kek".into(),
    };

    // First start on KMS: the first key made by GenerateDataKey.
    let node = db
        .open(on_kms())
        .await
        .expect("a fresh stack starts on KMS");
    let a = node.seal_secret("sealed on AWS").await.unwrap();
    assert_eq!(
        count(&aws.calls(), "generate_data_key", 200),
        1,
        "{:?}",
        aws.calls()
    );
    drop(node);

    // Another node: the ring unwrapped once, reads ask nothing.
    aws.clear_calls();
    let other = db.open(on_kms()).await.unwrap();
    assert_eq!(count(&aws.calls(), "decrypt", 200), 1, "{:?}", aws.calls());
    aws.clear_calls();
    for _ in 0..20 {
        assert_eq!(other.open_secret(&a).await.unwrap(), "sealed on AWS");
    }
    assert!(
        aws.calls().is_empty(),
        "reads called KMS: {:?}",
        aws.calls()
    );
    drop(other);

    // Down for longer than the SDK's own three attempts: the node waits.
    aws.clear_calls();
    aws.unavailable(5);
    let waited = Instant::now();
    db.open(on_kms()).await.expect("waited for KMS");
    assert!(waited.elapsed() < Duration::from_secs(60));
    assert_eq!(count(&aws.calls(), "decrypt", 500), 5, "{:?}", aws.calls());

    // Disabled: at once, by its name.
    aws.set_key_enabled(&arn, false);
    let started = Instant::now();
    let e = db
        .open(on_kms())
        .await
        .err()
        .expect("opened on a disabled key");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a refusal was retried"
    );
    assert!(format!("{e:#}").contains("DisabledException"), "{e:#}");
    aws.set_key_enabled(&arn, true);

    // To a local key and back by rewrap.
    std::env::set_var("FCP_PREVIOUS_AWS_KMS_KEY_ID", "alias/fcp-kek");
    let moving = db
        .open(local())
        .await
        .expect("local with the previous KMS key");
    let report = moving.rewrap_encryption_keys().await.unwrap();
    assert_eq!(
        (report.rewrapped, report.already_current),
        (1, 0),
        "{report:?}"
    );
    drop(moving);
    std::env::remove_var("FCP_PREVIOUS_AWS_KMS_KEY_ID");
    std::env::set_var("FCP_PREVIOUS_MASTER_KEY", LOCAL_KEY);
    let back = db
        .open(on_kms())
        .await
        .expect("KMS with the previous local key");
    let report = back.rewrap_encryption_keys().await.unwrap();
    assert_eq!(
        (report.rewrapped, report.already_current),
        (1, 0),
        "{report:?}"
    );
    drop(back);
    std::env::remove_var("FCP_PREVIOUS_MASTER_KEY");
    let last = db.open(on_kms()).await.unwrap();
    assert_eq!(last.open_secret(&a).await.unwrap(), "sealed on AWS");
    drop(last);

    for v in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_REGION",
        "AWS_ENDPOINT_URL_KMS",
    ] {
        std::env::remove_var(v);
    }
    db.drop_it().await;
}

/// Wait up to ten seconds for the process's KEK status to be `ok`.
async fn kek_status_becomes(ok: bool) -> Result<(), String> {
    let status = fcp_core::service_health::kek_status().expect("a KEK status registered");
    let started = Instant::now();
    loop {
        let now = status.kek_status();
        if now.is_ok() == ok || started.elapsed() > Duration::from_secs(10) {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_node_notices_when_its_kek_goes() {
    let Some(db) = Db::new().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the KEK watch test");
        return;
    };
    let _env = ENV.lock().await;
    let aws = StandInAws::start().await.unwrap();
    let arn = aws.create_key(None);
    let (id, secret) = aws.credentials_for("fcp-node");
    aws.grant("fcp-node", &arn, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    std::env::set_var("AWS_ACCESS_KEY_ID", &id);
    std::env::set_var("AWS_SECRET_ACCESS_KEY", &secret);
    std::env::set_var("AWS_REGION", aws.region());
    std::env::set_var("AWS_ENDPOINT_URL_KMS", aws.url());
    std::env::remove_var("FCP_PREVIOUS_MASTER_KEY");
    std::env::set_var("FCP_KEK_CHECK_SECS", "1");
    let on_kms = || EncryptionSettings::AwsKms {
        key_id: arn.clone(),
    };

    let node = db.open(on_kms()).await.unwrap();
    let a = node.seal_secret("held by a running node").await.unwrap();
    assert_eq!(kek_status_becomes(true).await, Ok(()));
    // Checked on its own clock: asked as often as a beacon likes (here
    // every 100 ms), the key manager is asked once a second at most.
    let status = fcp_core::service_health::kek_status().unwrap();
    for _ in 0..25 {
        assert_eq!(status.kek_status(), Ok(()));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let checks = aws.calls().iter().filter(|c| c.op == "encrypt").count();
    assert!((1..=4).contains(&checks), "{:?}", aws.calls());

    // The grant goes: the node keeps working on the keys it holds, its
    // check fails naming the key and why, and a restart is refused.
    aws.revoke("fcp-node", &arn);
    let failing = kek_status_becomes(false)
        .await
        .expect_err("the check kept passing");
    assert!(failing.starts_with(&format!("aws-kms:{arn}")), "{failing}");
    assert!(failing.contains("AccessDeniedException"), "{failing}");
    assert_eq!(
        node.open_secret(&a).await.unwrap(),
        "held by a running node"
    );
    assert!(
        db.open(on_kms()).await.is_err(),
        "a node started without its KEK"
    );

    // Back: the check passes again, and so does a start.
    aws.grant("fcp-node", &arn, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    assert_eq!(kek_status_becomes(true).await, Ok(()));
    drop(
        db.open(on_kms())
            .await
            .expect("starts once the KEK answers"),
    );

    for v in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_REGION",
        "AWS_ENDPOINT_URL_KMS",
        "FCP_KEK_CHECK_SECS",
    ] {
        std::env::remove_var(v);
    }
    drop(node);
    db.drop_it().await;
}

/// What `fcp-admin --check-kek` answers before a restored stack starts
/// (K3): the environment's KEK opens the ring or the answer says why not.
#[tokio::test]
async fn a_restore_checks_the_key_ring_with_the_environment_s_kek() {
    let Some(db) = Db::new().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the key ring check test");
        return;
    };
    let _env = ENV.lock().await;
    let aws = StandInAws::start().await.unwrap();
    let arn = aws.create_key(None);
    let (id, secret) = aws.credentials_for("restorer");
    aws.grant("restorer", &arn, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    std::env::set_var("AWS_ACCESS_KEY_ID", &id);
    std::env::set_var("AWS_SECRET_ACCESS_KEY", &secret);
    std::env::set_var("AWS_REGION", aws.region());
    std::env::set_var("AWS_ENDPOINT_URL_KMS", aws.url());
    std::env::remove_var("FCP_PREVIOUS_MASTER_KEY");
    // A backup's database: a ring under the KMS key.
    drop(
        db.open(EncryptionSettings::AwsKms {
            key_id: arn.clone(),
        })
        .await
        .unwrap(),
    );

    std::env::set_var("FCP_ENCRYPTION_PROVIDER", "aws-kms");
    std::env::set_var("FCP_AWS_KMS_KEY_ID", &arn);
    // Compose names a key file under KMS too; nobody made it.
    std::env::set_var("FCP_MASTER_KEY_FILE", "/nonexistent/master.key");
    let ok = PostgresStorage::check_key_ring(&db.url).await;
    // This host's account loses the key: refused, naming it, at once.
    aws.revoke("restorer", &arn);
    let started = Instant::now();
    let refused = PostgresStorage::check_key_ring(&db.url).await;
    let refused_in = started.elapsed();
    // A local key is not the ring's KEK.
    std::env::set_var("FCP_ENCRYPTION_PROVIDER", "local");
    std::env::set_var("FCP_MASTER_KEY", LOCAL_KEY);
    let wrong = PostgresStorage::check_key_ring(&db.url).await;
    for v in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_REGION",
        "AWS_ENDPOINT_URL_KMS",
        "FCP_ENCRYPTION_PROVIDER",
        "FCP_AWS_KMS_KEY_ID",
        "FCP_MASTER_KEY_FILE",
        "FCP_MASTER_KEY",
    ] {
        std::env::remove_var(v);
    }

    let ok = ok.unwrap();
    assert!(
        ok.starts_with(&format!("aws-kms:{arn} opens the key ring")),
        "{ok}"
    );
    let refused = format!("{:#}", refused.expect_err("opened without the grant"));
    assert!(
        refused.contains(&arn) && refused.contains("AccessDeniedException"),
        "{refused}"
    );
    assert!(
        refused_in < Duration::from_secs(10),
        "a refusal waited {refused_in:?}"
    );
    let wrong = format!(
        "{:#}",
        wrong.expect_err("a wrong local key opened the ring")
    );
    assert!(wrong.contains("local:"), "{wrong}");
    db.drop_it().await;
}

/// The recovery key (K3b): with `FCP_RECOVERY_RECIPIENT` set, every key is
/// also wrapped to it, a key made before it was set included; when the KMS
/// key is gone, `recover_key_ring` with the offline identity puts every key
/// under a new KEK and the secrets read again.
#[tokio::test]
async fn the_recovery_key_brings_the_secrets_back_when_the_kms_key_is_gone() {
    use age::secrecy::ExposeSecret;
    let Some(db) = Db::new().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the recovery key test");
        return;
    };
    let _env = ENV.lock().await;
    let aws = StandInAws::start().await.unwrap();
    let arn = aws.create_key(None);
    let (id, secret) = aws.credentials_for("fcp-node");
    aws.grant("fcp-node", &arn, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    std::env::set_var("AWS_ACCESS_KEY_ID", &id);
    std::env::set_var("AWS_SECRET_ACCESS_KEY", &secret);
    std::env::set_var("AWS_REGION", aws.region());
    std::env::set_var("AWS_ENDPOINT_URL_KMS", aws.url());
    std::env::remove_var("FCP_PREVIOUS_MASTER_KEY");
    std::env::remove_var("FCP_RECOVERY_RECIPIENT");
    let on_kms = || EncryptionSettings::AwsKms {
        key_id: arn.clone(),
    };
    let identity = age::x25519::Identity::generate();
    let recipient = identity.to_public().to_string();
    let identity_file = format!(
        "# public key: {recipient}\n{}\n",
        identity.to_string().expose_secret()
    );
    let stranger = age::x25519::Identity::generate();
    let recovery_rows = || async {
        let mut conn = PgConnection::connect(&db.url).await.unwrap();
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM data_encryption_keys
              WHERE recovery_wrapped IS NOT NULL AND recovery_recipient = $1",
        )
        .bind(&recipient)
        .fetch_one(&mut conn)
        .await
        .unwrap()
    };

    // A key made before the recovery key was set …
    let node = db.open(on_kms()).await.unwrap();
    let a = node
        .seal_secret("sealed before the recovery key")
        .await
        .unwrap();
    drop(node);
    assert_eq!(recovery_rows().await, 0);
    // … is wrapped to it the first time a node with it loads the ring, and
    // a key made after, at once.
    std::env::set_var("FCP_RECOVERY_RECIPIENT", &recipient);
    let node = db.open(on_kms()).await.unwrap();
    assert_eq!(recovery_rows().await, 1);
    let status = node.rotate_encryption_key().await.unwrap();
    assert_eq!(
        status.recovery_recipient.as_deref(),
        Some(recipient.as_str())
    );
    let b = node.seal_secret("sealed after").await.unwrap();
    assert_eq!(recovery_rows().await, 2);
    drop(node);

    // The KMS key goes: nothing starts.
    aws.schedule_key_deletion(&arn);
    assert!(
        db.open(on_kms()).await.is_err(),
        "a node started without its KEK"
    );

    // A new local key, and the recovery identity.
    std::env::set_var("FCP_ENCRYPTION_PROVIDER", "local");
    std::env::set_var("FCP_MASTER_KEY", LOCAL_KEY);
    // The wrong identity opens nothing, and changes nothing.
    let wrong = PostgresStorage::recover_key_ring(&db.url, stranger.to_string().expose_secret())
        .await
        .unwrap();
    assert_eq!(
        (wrong.rewrapped, wrong.unreadable.len()),
        (0, 2),
        "{wrong:?}"
    );
    let report = PostgresStorage::recover_key_ring(&db.url, &identity_file)
        .await
        .unwrap();
    assert_eq!(
        (report.rewrapped, report.already_current),
        (2, 0),
        "{report:?}"
    );
    assert!(report.unreadable.is_empty(), "{report:?}");
    let again = PostgresStorage::recover_key_ring(&db.url, &identity_file)
        .await
        .unwrap();
    assert_eq!(again.already_current, 2, "{again:?}");

    // Under the new key, every secret reads.
    let node = db.open(local()).await.expect("the recovered ring opens");
    assert_eq!(
        node.open_secret(&a).await.unwrap(),
        "sealed before the recovery key"
    );
    assert_eq!(node.open_secret(&b).await.unwrap(), "sealed after");
    assert_eq!(recovery_rows().await, 2, "the recovery copies stay");
    drop(node);

    for v in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_REGION",
        "AWS_ENDPOINT_URL_KMS",
        "FCP_RECOVERY_RECIPIENT",
        "FCP_ENCRYPTION_PROVIDER",
        "FCP_MASTER_KEY",
    ] {
        std::env::remove_var(v);
    }
    db.drop_it().await;
}
