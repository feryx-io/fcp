//! Transport layer initialization for fcp-registrar.

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use bytes::Bytes;
use sip_transaction::{TransportContext, TransportDispatcher, TransportKind};
use sip_transport::{
    pool::ConnectionPool, run_tcp, run_udp, send_stream, send_udp, DefaultTransportPolicy,
    InboundPacket, TransportPolicy,
};
use std::sync::Arc;
use tokio::{net::UdpSocket, sync::mpsc};
use tracing::info;

#[derive(Debug, Clone)]
pub struct RegistrarTransportConfig {
    pub udp_bind: String,
    pub tcp_bind: String,
    pub tls_bind: Option<String>,
    pub ws_bind: Option<String>,
    pub wss_bind: Option<String>,
    pub tls_cert_path: Option<String>,
    pub tls_key_path: Option<String>,
    /// Where the identity's files are now (the node's settings), read at
    /// every reload check (`docs/LIVE_SETTINGS.md` L1); `None` keeps the
    /// paths above, their files still watched.
    pub tls_source: Option<fcp_sip::listener::TlsSource>,
}

/// Start the configured SIP transport layers.
///
/// Returns the transport dispatcher and UDP socket reference.
pub async fn start_transports(
    config: &RegistrarTransportConfig,
    tx: mpsc::Sender<InboundPacket>,
) -> Result<(Arc<dyn TransportDispatcher>, Arc<UdpSocket>)> {
    let udp_socket = Arc::new(UdpSocket::bind(&config.udp_bind).await?);
    let recv_socket = Arc::clone(&udp_socket);

    let tcp_pool = Arc::new(ConnectionPool::new());
    let tls_client_config = fcp_sip::transport::RealTransportDispatcher::load_tls_client_config()
        .context("failed to load TLS client configuration for registrar")?;

    let dispatcher = Arc::new(RegistrarTransportDispatcher::new(
        Arc::clone(&udp_socket),
        Arc::new(DefaultTransportPolicy::default()),
        tcp_pool,
        tls_client_config,
    ));

    tokio::spawn({
        let tx = tx.clone();
        async move {
            if let Err(e) = run_udp(recv_socket, tx).await {
                tracing::error!(%e, "UDP listener exited");
            }
        }
    });

    tokio::spawn({
        let bind = config.tcp_bind.clone();
        let tx = tx.clone();
        async move {
            if let Err(e) = run_tcp(&bind, tx).await {
                tracing::error!(%e, "TCP listener exited");
            }
        }
    });

    // The TLS and WSS listeners' identity, one for both, kept current.
    let identity = if config.tls_bind.is_some() || config.wss_bind.is_some() {
        Some(identity(config).context("failed to load TLS server configuration for registrar")?)
    } else {
        None
    };

    if let (Some(bind), Some(identity)) = (&config.tls_bind, &identity) {
        let server_config = identity.swappable();
        let bind = bind.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Err(e) =
                sip_transport::run_tls_with_swappable_config(&bind, server_config, tx).await
            {
                tracing::error!(%e, "TLS listener exited");
            }
        });
    }

    if let Some(ref bind) = config.ws_bind {
        let bind = bind.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Err(e) = sip_transport::run_ws(&bind, tx).await {
                tracing::error!(%e, "WS listener exited");
            }
        });
    }

    if let (Some(bind), Some(identity)) = (&config.wss_bind, &identity) {
        let server_config = identity.swappable();
        let bind = bind.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Err(e) =
                sip_transport::run_wss_with_swappable_config(&bind, server_config, tx).await
            {
                tracing::error!(%e, "WSS listener exited");
            }
        });
    }

    info!(
        udp = %config.udp_bind,
        tcp = %config.tcp_bind,
        tls = ?config.tls_bind,
        ws = ?config.ws_bind,
        wss = ?config.wss_bind,
        "SIP transports started"
    );

    Ok((dispatcher, udp_socket))
}

struct RegistrarTransportDispatcher {
    udp_socket: Arc<UdpSocket>,
    policy: Arc<dyn TransportPolicy>,
    tcp_pool: Arc<ConnectionPool>,
    tls_client_config: Arc<tokio_rustls::rustls::ClientConfig>,
}

impl RegistrarTransportDispatcher {
    fn new(
        udp_socket: Arc<UdpSocket>,
        policy: Arc<dyn TransportPolicy>,
        tcp_pool: Arc<ConnectionPool>,
        tls_client_config: Arc<tokio_rustls::rustls::ClientConfig>,
    ) -> Self {
        Self {
            udp_socket,
            policy,
            tcp_pool,
            tls_client_config,
        }
    }
}

#[async_trait]
impl TransportDispatcher for RegistrarTransportDispatcher {
    async fn dispatch(&self, ctx: &TransportContext, payload: Bytes) -> Result<()> {
        let desired = to_sip_transport(ctx.transport());
        let selected = self.policy.choose(desired, payload.len(), false);

        match selected {
            sip_transport::TransportKind::Udp => {
                send_udp(self.udp_socket.as_ref(), &ctx.peer(), &payload).await?;
            }
            sip_transport::TransportKind::Tcp => {
                if let Some(writer) = &ctx.stream() {
                    send_stream(selected, writer, payload).await?;
                } else {
                    self.tcp_pool.send_tcp(ctx.peer(), payload).await?;
                }
            }
            sip_transport::TransportKind::Tls => {
                if let Some(writer) = &ctx.stream() {
                    send_stream(selected, writer, payload).await?;
                } else {
                    let server_name = ctx
                        .server_name()
                        .map(str::to_owned)
                        .unwrap_or_else(|| ctx.peer().ip().to_string());
                    let tls_config = sip_transport::TlsConfig::new(
                        server_name,
                        Arc::clone(&self.tls_client_config),
                    );
                    sip_transport::send_tls(&ctx.peer(), &payload, &tls_config).await?;
                }
            }
            sip_transport::TransportKind::Ws | sip_transport::TransportKind::Wss => {
                if let Some(writer) = &ctx.stream() {
                    send_stream(selected, writer, payload).await?;
                } else {
                    let secure = matches!(selected, sip_transport::TransportKind::Wss);
                    let url = ctx
                        .ws_uri()
                        .map(str::to_owned)
                        .unwrap_or_else(|| fcp_sip::transport::websocket_url(ctx, secure));
                    self.tcp_pool.send_ws(&url, payload).await?;
                }
            }
            other => {
                return Err(anyhow!("Transport {:?} not supported by registrar", other));
            }
        }

        Ok(())
    }
}

fn identity(config: &RegistrarTransportConfig) -> Result<fcp_sip::listener::ReloadingServerConfig> {
    let source = config.tls_source.clone().unwrap_or_else(|| {
        let files = fcp_sip::listener::TlsFiles {
            cert: config.tls_cert_path.clone(),
            key: config.tls_key_path.clone(),
            ..Default::default()
        };
        fcp_sip::listener::TlsSource::new(move || files.clone())
    });
    fcp_sip::listener::reloading_server_config("sip", source)
}

fn to_sip_transport(kind: TransportKind) -> sip_transport::TransportKind {
    match kind {
        TransportKind::Udp => sip_transport::TransportKind::Udp,
        TransportKind::Tcp => sip_transport::TransportKind::Tcp,
        TransportKind::Tls => sip_transport::TransportKind::Tls,
        TransportKind::Ws => sip_transport::TransportKind::Ws,
        TransportKind::Wss => sip_transport::TransportKind::Wss,
        TransportKind::Sctp => sip_transport::TransportKind::Sctp,
        TransportKind::TlsSctp => sip_transport::TransportKind::TlsSctp,
    }
}

/// Map sip-transport TransportKind to sip-transaction TransportKind.
pub fn map_transport(kind: sip_transport::TransportKind) -> TransportKind {
    match kind {
        sip_transport::TransportKind::Udp => TransportKind::Udp,
        sip_transport::TransportKind::Tcp => TransportKind::Tcp,
        sip_transport::TransportKind::Tls => TransportKind::Tls,
        sip_transport::TransportKind::Sctp => TransportKind::Sctp,
        sip_transport::TransportKind::TlsSctp => TransportKind::TlsSctp,
        sip_transport::TransportKind::Ws => TransportKind::Ws,
        sip_transport::TransportKind::Wss => TransportKind::Wss,
    }
}
