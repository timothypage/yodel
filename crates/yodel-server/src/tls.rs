use std::sync::Arc;

use anyhow::{Context, Result};
use quinn::crypto::rustls::QuicServerConfig;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

/// Name in the certificate. Clients address servers by IP or arbitrary DNS
/// name, so this is only a placeholder; trust will come from pinning (v5).
const CERT_NAME: &str = "yodel";

/// Creates a fresh in-memory certificate and the TLS config that serves it.
pub fn self_signed() -> Result<(QuicServerConfig, CertificateDer<'static>)> {
    let generated = rcgen::generate_simple_self_signed([CERT_NAME.to_string()])
        .context("failed to generate a certificate")?;
    let certificate = generated.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(generated.signing_key.serialize_der());

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])? // QUIC requires 1.3
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key.into())?;
    config.alpn_protocols = vec![yodel_proto::ALPN.to_vec()];

    Ok((QuicServerConfig::try_from(config)?, certificate))
}
