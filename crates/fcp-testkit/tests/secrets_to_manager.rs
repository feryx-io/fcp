//! `deploy/docker-compose/scripts/secrets-to-manager.sh` (K6), run against
//! shims of `gcloud` and `aws` that keep secrets in files and log their
//! arguments: every secret in the stack's `.env` made once, granted, and
//! written back as a reference; `change-me` values replaced by random ones,
//! others and `--values` kept; a second run changes nothing; and no value
//! ever on a command line or in the output.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const GCLOUD: &str = r#"#!/bin/bash
# gcloud --project P --quiet secrets <describe|create|add-iam-policy-binding> NAME ...
echo "gcloud $*" >> "$SHIM/args.log"
shift 3
op=$2 name=$3
case "$op" in
  describe) [ -f "$SHIM/secrets/$name" ] ;;
  create) cat > "$SHIM/secrets/$name" ;;
  add-iam-policy-binding) echo "$name $5" >> "$SHIM/grants" ;;
esac
"#;

const AWS: &str = r#"#!/bin/bash
echo "aws $*" >> "$SHIM/args.log"
if [ "$1" = iam ]; then printf '%s' "$*" > "$SHIM/policy"; exit 0; fi
# aws --region R secretsmanager <describe-secret|create-secret> ...
op=$4
case "$op" in
  describe-secret) name=$6; [ -f "$SHIM/secrets/${name//\//_}" ] && echo "arn:aws:secretsmanager:r:1:secret:$name-AbC" ;;
  create-secret) name=$6; cat > "$SHIM/secrets/${name//\//_}"; echo "arn:aws:secretsmanager:r:1:secret:$name-AbC" ;;
esac
"#;

const DOTENV: &str = "HOST_IP=127.0.0.1\n\
POSTGRES_PASSWORD=fcp-compose-postgres-change-me\n\
FCP_ADMIN_AUTH_TOKEN=fcp-compose-admin-token-change-me\n\
FCP_EVENTS_AUTH_TOKEN=an-operator-chosen-token\n\
FCP_CONFERENCE_JOIN_SECRET=fcp-compose-join-secret-change-me\n\
FCP_MEDIA_AUTH_TOKENS=fcp-compose-media-token-change-me\n\
FCP_TTS_AUTH_TOKENS=gcp-sm://projects/p/secrets/already\n";

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../deploy/docker-compose/scripts/secrets-to-manager.sh")
}

struct Shim {
    dir: tempfile::TempDir,
}

impl Shim {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        std::fs::create_dir(dir.path().join("secrets")).unwrap();
        for (name, body) in [("gcloud", GCLOUD), ("aws", AWS)] {
            let p = dir.path().join("bin").join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.path().join(".env"), DOTENV).unwrap();
        Shim { dir }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let path = format!(
            "{}:{}",
            self.path("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let out = Command::new("bash")
            .arg(script())
            .args(args)
            .arg("--env")
            .arg(self.path(".env"))
            .arg("--out")
            .arg(self.path("refs.env"))
            .env("PATH", path)
            .env("SHIM", self.dir.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        (out.status.success(), stderr)
    }

    fn secrets(&self) -> BTreeMap<String, String> {
        std::fs::read_dir(self.path("secrets"))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().to_string(),
                    std::fs::read_to_string(e.path()).unwrap(),
                )
            })
            .collect()
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap_or_default()
    }

    /// No value the manager holds on any command line or in the output.
    fn assert_no_value_leaked(&self) {
        let args = self.read("args.log");
        let refs = self.read("refs.env");
        for (name, value) in self.secrets() {
            assert!(!args.contains(&value), "{name}'s value on a command line");
            assert!(!refs.contains(&value), "{name}'s value in the output");
        }
    }
}

#[test]
fn google_secret_manager() {
    let shim = Shim::new();
    let (ok, stderr) = shim.run(&[
        "gcp",
        "--project",
        "proj",
        "--grant",
        "vm@proj.iam.gserviceaccount.com",
    ]);
    assert!(ok, "{stderr}");
    assert_eq!(
        shim.read("refs.env"),
        "POSTGRES_PASSWORD=gcp-sm://projects/proj/secrets/fcp-postgres-password\n\
         FCP_ADMIN_AUTH_TOKEN=gcp-sm://projects/proj/secrets/fcp-admin-auth-token\n\
         FCP_EVENTS_AUTH_TOKEN=gcp-sm://projects/proj/secrets/fcp-events-auth-token\n\
         FCP_CONFERENCE_JOIN_SECRET=gcp-sm://projects/proj/secrets/fcp-conference-join-secret\n\
         FCP_MEDIA_AUTH_TOKENS=gcp-sm://projects/proj/secrets/fcp-media-auth-tokens\n",
        "every secret but the one already a reference"
    );
    let secrets = shim.secrets();
    assert_eq!(secrets.len(), 5);
    assert_eq!(
        secrets["fcp-events-auth-token"], "an-operator-chosen-token",
        "a value that is not change-me kept"
    );
    for (name, value) in &secrets {
        if name != "fcp-events-auth-token" {
            assert!(
                value.len() == 48 && value.chars().all(|c| c.is_ascii_hexdigit()),
                "{name} made random: {value:?}"
            );
        }
    }
    let grants = shim.read("grants");
    assert_eq!(grants.lines().count(), 5, "{grants}");
    assert!(grants
        .lines()
        .all(|l| l.ends_with("serviceAccount:vm@proj.iam.gserviceaccount.com")));
    shim.assert_no_value_leaked();

    // Again: every secret kept, not a new version, the same references.
    let refs = shim.read("refs.env");
    let (ok, stderr) = shim.run(&[
        "gcp",
        "--project",
        "proj",
        "--grant",
        "vm@proj.iam.gserviceaccount.com",
    ]);
    assert!(ok, "{stderr}");
    assert_eq!(stderr.matches("kept ").count(), 5, "{stderr}");
    assert_eq!(shim.secrets(), secrets);
    assert_eq!(shim.read("refs.env"), refs);
}

#[test]
fn aws_secrets_manager_with_a_running_stacks_values() {
    let shim = Shim::new();
    // A running stack's secrets (D8's secrets.env) moved as they are.
    std::fs::write(
        shim.path("secrets.env"),
        "POSTGRES_PASSWORD=the-running-password\nFCP_ADMIN_AUTH_TOKEN=the-running-admin-token\n",
    )
    .unwrap();
    let values = shim.path("secrets.env");
    let (ok, stderr) = shim.run(&[
        "aws",
        "--role",
        "fcp-host",
        "--region",
        "eu-west-1",
        "--values",
        values.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    let refs = shim.read("refs.env");
    assert!(
        refs.contains("POSTGRES_PASSWORD=aws-sm://fcp/postgres-password\n"),
        "{refs}"
    );
    assert!(
        refs.contains("FCP_MEDIA_AUTH_TOKENS=aws-sm://fcp/media-auth-tokens\n"),
        "{refs}"
    );
    assert!(refs.ends_with("AWS_REGION=eu-west-1\n"), "{refs}");
    let secrets = shim.secrets();
    assert_eq!(secrets["fcp_postgres-password"], "the-running-password");
    assert_eq!(secrets["fcp_admin-auth-token"], "the-running-admin-token");
    // One policy on the role naming exactly the five, and reading only.
    let policy = shim.read("policy");
    assert!(policy.contains("--role-name fcp-host"), "{policy}");
    assert!(
        policy.contains("\"Action\":\"secretsmanager:GetSecretValue\""),
        "{policy}"
    );
    assert_eq!(
        policy.matches("arn:aws:secretsmanager:").count(),
        5,
        "{policy}"
    );
    shim.assert_no_value_leaked();
}

#[test]
fn refuses_without_its_principal() {
    let shim = Shim::new();
    let (ok, stderr) = shim.run(&["gcp", "--project", "proj"]);
    assert!(!ok);
    assert!(
        stderr.contains("gcp needs --project and --grant"),
        "{stderr}"
    );
    let (ok, stderr) = shim.run(&["aws", "--region", "eu-west-1"]);
    assert!(!ok);
    assert!(stderr.contains("aws needs --role"), "{stderr}");
    assert!(shim.secrets().is_empty());
}
