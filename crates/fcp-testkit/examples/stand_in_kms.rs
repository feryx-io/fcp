//! The Cloud KMS stand-in as a process, for the compose stack's KMS leg in
//! the nightly (`docs/KEY_MANAGEMENT.md` K3b): the stack's containers reach
//! it at the runner's address as Cloud KMS and as the GCE metadata server.
//!
//! ```text
//! cargo run -p fcp-testkit --example stand_in_kms -- <bind> <host> <env file> <identity file>
//! ```
//!
//! Binds `<bind>` (`0.0.0.0:18443`), makes one key the metadata server's
//! service account may use, and writes the lines for the stack's `.env`
//! to `<env file>`: the provider, the key, the endpoint, the metadata host
//! and a recovery recipient whose identity goes to `<identity file>`, as an
//! installer keeps it off the box. Then serves until killed.

use age::secrecy::ExposeSecret;
use fcp_testkit::key_managers::{KeyOp, StandInGcp};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [bind, host, env_file, identity_file] = args.as_slice() else {
        anyhow::bail!("usage: stand_in_kms <bind> <host> <env file> <identity file>");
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
    std::fs::write(
        env_file,
        format!(
            "FCP_ENCRYPTION_PROVIDER=gcp-kms\nFCP_GCP_KMS_KEY={key}\nFCP_GCP_KMS_ENDPOINT={url}\n\
             GCE_METADATA_HOST={meta}\nFCP_RECOVERY_RECIPIENT={recipient}\n",
            url = gcp.url(),
            meta = gcp.metadata_host(),
        ),
    )?;
    println!("Cloud KMS stand-in at {} with {key}", gcp.url());
    tokio::signal::ctrl_c().await?;
    println!("calls: {}", gcp.calls().len());
    Ok(())
}
