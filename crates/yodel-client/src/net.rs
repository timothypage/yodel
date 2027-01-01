//! Opens a QUIC connection to a server.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, anyhow};
use quinn::{Connection, Endpoint, TransportConfig, crypto::rustls::QuicClientConfig};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use tokio::time::timeout;

use crate::addr::ServerAddr;

/// How long to wait for each address before trying the next.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Keeps quiet connections open; the server drops them after 15s of silence.
const KEEP_ALIVE: Duration = Duration::from_secs(5);

/// TLS needs some server name. Nothing checks it in v0.
const SERVER_NAME: &str = "yodel";

/// The endpoint must outlive the connection for it to close cleanly.
pub async fn connect(server: &ServerAddr) -> Result<(Endpoint, Connection)> {
    let mut addrs: Vec<SocketAddr> = tokio::net::lookup_host((server.host.as_str(), server.port))
        .await
        .with_context(|| format!("could not look up {}", server.host))?
        .collect();
    // Servers listen on IPv4 by default, but `localhost` often resolves to ::1
    // first. UDP gives no quick "refused", so a wrong guess costs a timeout.
    addrs.sort_by_key(|addr| addr.is_ipv6());

    let config = client_config()?;
    let mut last_error = anyhow!("{} has no addresses", server.host);
    for addr in addrs {
        match try_connect(addr, config.clone()).await {
            Ok(connected) => return Ok(connected),
            Err(e) => last_error = e,
        }
    }
    Err(last_error.context(format!("could not connect to {server}")))
}

async fn try_connect(
    addr: SocketAddr,
    config: quinn::ClientConfig,
) -> Result<(Endpoint, Connection)> {
    let local: SocketAddr = if addr.is_ipv6() {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    };
    let endpoint = Endpoint::client(local).context("failed to open a UDP socket")?;
    let connecting = endpoint.connect_with(config, addr, SERVER_NAME)?;
    let connection = timeout(CONNECT_TIMEOUT, connecting).await.map_err(|_| {
        anyhow!("no response from {addr} (is the server running, and its UDP port open?)")
    })??;
    Ok((endpoint, connection))
}

fn client_config() -> Result<quinn::ClientConfig> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut crypto = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyServer(provider)))
        .with_no_client_auth();
    crypto.alpn_protocols = vec![yodel_proto::ALPN.to_vec()];

    let mut transport = TransportConfig::default();
    transport
        .keep_alive_interval(Some(KEEP_ALIVE))
        .datagram_send_buffer_size(yodel_proto::DATAGRAM_SEND_BUFFER_BYTES);

    let mut config = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(crypto)?));
    config.transport_config(Arc::new(transport));
    Ok(config)
}

/// v0 ONLY, replaced by TOFU pinning in v5.
///
/// Accepts any certificate. Traffic is encrypted, but nothing proves who is on
/// the other end, so an active attacker could impersonate the server.
#[derive(Debug)]
struct AcceptAnyServer(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptAnyServer {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    // The signature checks stay real: they prove the server holds the key for
    // the certificate it showed, which pinning will rely on.

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
