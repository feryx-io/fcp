//! TLS for the test floor's clients (`docs/PRODUCTION_STACK.md` phase 3):
//! a rustls client configuration trusting one CA, and the process-level
//! crypto provider rustls 0.23 needs before any configuration is built.

use std::path::Path;
use std::sync::Arc;
use tokio_rustls::rustls::pki_types::CertificateDer;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

/// Install a default crypto provider if the process has none yet (the
/// binaries do the same; a test process built from the testkit alone
/// has not).
pub fn ensure_crypto_provider() {
    use tokio_rustls::rustls::crypto::{aws_lc_rs, CryptoProvider};
    if CryptoProvider::get_default().is_none() {
        let _ = aws_lc_rs::default_provider().install_default();
    }
}

/// The certificates in a PEM file.
pub fn read_certs(pem: &Path) -> anyhow::Result<Vec<CertificateDer<'static>>> {
    let file =
        std::fs::File::open(pem).map_err(|e| anyhow::anyhow!("open {}: {e}", pem.display()))?;
    let certs = rustls_pemfile::certs(&mut std::io::BufReader::new(file))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| anyhow::anyhow!("read {}: {e}", pem.display()))?;
    if certs.is_empty() {
        anyhow::bail!("{}: no certificate", pem.display());
    }
    Ok(certs)
}

/// A client configuration that trusts `ca_pem` and nothing else.
pub fn client_config(ca_pem: &Path) -> anyhow::Result<Arc<ClientConfig>> {
    ensure_crypto_provider();
    let mut roots = RootCertStore::empty();
    for cert in read_certs(ca_pem)? {
        roots.add(cert)?;
    }
    Ok(Arc::new(
        ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

/// A TLS handshake with `addr` as `name`, trusting `ca_pem` alone: the
/// connection, kept open, and the leaf certificate the server presented
/// (`docs/LIVE_SETTINGS.md` L1's tests of a renewed identity).
pub async fn handshake(
    addr: std::net::SocketAddr,
    ca_pem: &Path,
    name: &str,
) -> anyhow::Result<(
    tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    CertificateDer<'static>,
)> {
    let config = client_config(ca_pem)?;
    let stream = tokio::net::TcpStream::connect(addr).await?;
    let server_name = tokio_rustls::rustls::pki_types::ServerName::try_from(name.to_string())?;
    let tls = tokio_rustls::TlsConnector::from(config)
        .connect(server_name, stream)
        .await?;
    let leaf = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first().cloned())
        .ok_or_else(|| anyhow::anyhow!("no certificate presented"))?;
    Ok((tls, leaf))
}
