//! Yodel server library. The binary is a thin wrapper so tests can run a server in-process.

#[allow(dead_code)] // the server starts using storage in the next steps of v2
mod database;
mod session;
mod state;
#[allow(dead_code)]
mod storage;
mod tls;

use std::{
    net::SocketAddr,
    pin::pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result};
use quinn::{Endpoint, TransportConfig, VarInt};
use rustls::pki_types::CertificateDer;
use tokio::time::timeout;
use tracing::{Instrument, info, info_span};
use yodel_proto::DATAGRAM_SEND_BUFFER_BYTES;

use state::ServerState;

/// A connection that stays silent this long is considered dead. Clients send
/// keep-alives well within it.
const IDLE_TIMEOUT: Duration = Duration::from_secs(15);

/// How long shutdown may spend saying goodbye to clients.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// QUIC close code for a server that is shutting down.
const CLOSE_SHUTDOWN: VarInt = VarInt::from_u32(4);

pub struct Server {
    endpoint: Endpoint,
    certificate: CertificateDer<'static>,
    state: Arc<Mutex<ServerState>>,
}

impl Server {
    /// Generates a certificate and binds the UDP socket. Port 0 picks a free
    /// port; see [`Server::local_addr`]. Must be called within a tokio runtime.
    pub fn bind(addr: SocketAddr) -> Result<Self> {
        let (crypto, certificate) = tls::self_signed()?;
        let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        config.transport_config(Arc::new(transport_config()?));

        let endpoint = Endpoint::server(config, addr)
            .with_context(|| format!("failed to listen on UDP {addr}"))?;
        Ok(Self {
            endpoint,
            certificate,
            state: Arc::default(),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.endpoint
            .local_addr()
            .context("failed to read the listening address")
    }

    /// The self-signed certificate generated for this run.
    pub fn certificate(&self) -> &CertificateDer<'static> {
        &self.certificate
    }

    /// Accepts connections until `shutdown` completes, then disconnects everyone.
    /// Each connection gets its own task, so a misbehaving client can't affect
    /// the loop or other clients.
    pub async fn run(self, shutdown: impl Future<Output = ()>) {
        let mut shutdown = pin!(shutdown);
        loop {
            let incoming = tokio::select! {
                incoming = self.endpoint.accept() => incoming,
                () = &mut shutdown => break,
            };
            let Some(incoming) = incoming else { break };

            let span = info_span!("conn", remote = %incoming.remote_address());
            let state = self.state.clone();
            tokio::spawn(
                async move {
                    if let Err(e) = session::handle(incoming, state).await {
                        info!("connection failed: {e:#}");
                    }
                }
                .instrument(span),
            );
        }

        info!("shutting down");
        self.endpoint
            .close(CLOSE_SHUTDOWN, b"server is shutting down");
        // Give the goodbyes a moment to go out, or clients would have to time out.
        let _ = timeout(SHUTDOWN_TIMEOUT, self.endpoint.wait_idle()).await;
    }
}

fn transport_config() -> Result<TransportConfig> {
    let mut transport = TransportConfig::default();
    transport
        .max_idle_timeout(Some(IDLE_TIMEOUT.try_into()?))
        // Clients open exactly one stream: the control stream.
        .max_concurrent_bidi_streams(1u8.into())
        .max_concurrent_uni_streams(0u8.into())
        .datagram_send_buffer_size(DATAGRAM_SEND_BUFFER_BYTES);
    Ok(transport)
}
