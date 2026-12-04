//! The Cloud KMS stand-in as a process, for the compose stack's KMS leg in
//! the nightly (`docs/KEY_MANAGEMENT.md` K3b): the stack's containers reach
//! it at the runner's address as Cloud KMS and as the GCE metadata server.
//!
//! ```text
//! cargo run -p fcp-testkit --example stand_in_kms -- <bind> <host> <env file> <identity file> [<.env>]
//! ```
//!
//! Binds `<bind>` (`0.0.0.0:18443`), makes one key the metadata server's
//! service account may use, and writes the lines for the stack's `.env`
//! to `<env file>`: the provider, the key, the endpoint, the metadata host
//! and a recovery recipient whose identity goes to `<identity file>`, as an
//! installer keeps it off the box. Then serves until killed.
//!
//! Given the stack's `.env`, it is also Secret Manager (K6): each secret in
//! it (`POSTGRES_PASSWORD` and every `*_TOKEN(S)`/`*_SECRET`) is put in the
//! manager, granted to the service account, and its line in `<env file>`
//! names it by reference — all but the two tokens the nightly's checks
//! drive the stack with, which an operator would read from the manager.

use age::secrecy::ExposeSecret;
use fcp_testkit::key_managers::{KeyOp, StandInGcp};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (bind, host, env_file, identity_file, dotenv) = match args.as_slice() {
        [b, h, e, i] => (b, h, e, i, None),
        [b, h, e, i, d] => (b, h, e, i, Some(d)),
        _ => anyhow::bail!("usage: stand_in_kms <bind> <host> <env file> <identity file> [<.env>]"),
    };
    let gcp = StandInGcp::start_on(bind, Some(host)).await?;
    let sa = "fcp-stack@fcp-nightly.iam.gserviceaccount.com";
    let key = gcp.create_key("fcp-nightly", "us-central1", "fcp", "kek");
    gcp.grant(sa, &key, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    gcp.set_default_account(sa, true);

    let identity = age::x25519::Identity::generate();
    let recipient = identity.to_public().to_string();
    std::fs::write(
        identity_file,
        format!(
            "# the stack's recovery key\n# public key: {recipient}\n{}\n",
            identity.to_string().expose_secret()
        ),
    )?;
    let mut lines = format!(
        "FCP_ENCRYPTION_PROVIDER=gcp-kms\nFCP_GCP_KMS_KEY={key}\nFCP_GCP_KMS_ENDPOINT={url}\n\
         GCE_METADATA_HOST={meta}\nFCP_RECOVERY_RECIPIENT={recipient}\n",
        url = gcp.url(),
        meta = gcp.metadata_host(),
    );
    if let Some(dotenv) = dotenv {
        lines.push_str(&format!("FCP_GCP_SECRET_MANAGER_ENDPOINT={}\n", gcp.url()));
        for line in std::fs::read_to_string(dotenv)?.lines() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let secret = name == "POSTGRES_PASSWORD"
                || name.ends_with("_TOKEN")
                || name.ends_with("_TOKENS")
                || name.ends_with("_SECRET");
            let driven = ["FCP_ADMIN_AUTH_TOKEN", "FCP_CALL_MANAGER_API_TOKEN"];
            if !secret || driven.contains(&name) || value.is_empty() {
                continue;
            }
            let id = name.to_lowercase().replace('_', "-");
            gcp.put_secret("fcp-nightly", &id, value.as_bytes());
            let resource = format!("projects/fcp-nightly/secrets/{id}");
            gcp.grant(sa, &resource, &[KeyOp::Access]);
            lines.push_str(&format!("{name}=gcp-sm://{resource}\n"));
        }
    }
    std::fs::write(env_file, lines)?;
    println!("Cloud KMS stand-in at {} with {key}", gcp.url());
    tokio::signal::ctrl_c().await?;
    println!("calls: {}", gcp.calls().len());
    Ok(())
}
