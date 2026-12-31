use std::net::SocketAddr;

use anyhow::Result;
use clap::Parser;
use tracing::{info, level_filters::LevelFilter};
use tracing_subscriber::EnvFilter;
use yodel_server::Server;

/// Tiny self-hosted chat server.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// UDP address to listen on
    #[arg(long, default_value_t = SocketAddr::from(([0, 0, 0, 0], yodel_proto::DEFAULT_PORT)))]
    listen: SocketAddr,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            // Override with e.g. RUST_LOG=yodel_server=debug
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();

    let server = Server::bind(args.listen)?;
    info!("listening on {} (UDP)", server.local_addr()?);
    server.run().await;
    Ok(())
}
