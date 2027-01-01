//! Yodel server library. The binary is a thin wrapper so tests can run a server in-process.

mod database;
mod session;
mod state;
mod storage;
mod tls;

use std::{
    net::SocketAddr,
    path::Path,
    pin::pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result};
use quinn::{Endpoint, TransportConfig, VarInt};
use rustls::pki_types::CertificateDer;
use tokio::time::timeout;
use tracing::{Instrument, error, info, info_span};
use yodel_proto::DATAGRAM_SEND_BUFFER_BYTES;

use state::ServerState;
use storage::Storage;

/// A connection that stays silent this long is considered dead. Clients send
/// keep-alives well within it.
const IDLE_TIMEOUT: Duration = Duration::from_secs(15);

/// How long shutdown may spend saying goodbye to clients.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// How long shutdown may spend saving chat that is still queued.
const STORAGE_TIMEOUT: Duration = Duration::from_secs(5);

/// QUIC close code for a server that is shutting down.
const CLOSE_SHUTDOWN: VarInt = VarInt::from_u32(4);

pub struct Server {
    endpoint: Endpoint,
    certificate: CertificateDer<'static>,
    state: Arc<Mutex<ServerState>>,
    storage: Storage,
}

impl Server {
    /// Generates a certificate, binds the UDP socket, and opens the database in
    /// `data_dir`, creating it if needed. Port 0 picks a free port; see
    /// [`Server::local_addr`]. Must be called within a tokio runtime.
    pub fn bind(addr: SocketAddr, data_dir: &Path) -> Result<Self> {
        let (crypto, certificate) = tls::self_signed()?;
        let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        config.transport_config(Arc::new(transport_config()?));

        let endpoint = Endpoint::server(config, addr)
            .with_context(|| format!("failed to listen on UDP {addr}"))?;
        let (storage, stored) = Storage::start(data_dir)?;
        let state = ServerState::new(storage.clone(), stored);
        Ok(Self {
            endpoint,
            certificate,
            state: Arc::new(Mutex::new(state)),
            storage,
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

    /// Accepts connections until `shutdown` completes, then disconnects everyone
    /// and closes the database.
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
            let (state, storage) = (self.state.clone(), self.storage.clone());
            tokio::spawn(
                async move {
                    if let Err(e) = session::handle(incoming, state, storage).await {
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

        match timeout(STORAGE_TIMEOUT, self.storage.shutdown()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => error!("failed to close the database: {e:#}"),
            Err(_) => error!("the disk is too slow, so the last messages may be lost"),
        }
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
