use std::{net::SocketAddr, path::PathBuf};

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

    /// Where to keep channels and chat history. Created if it doesn't exist
    #[arg(long, default_value = "yodel-data")]
    data_dir: PathBuf,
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

    let server = Server::bind(args.listen, &args.data_dir)?;
    info!("data is in {}", args.data_dir.canonicalize()?.display());
    info!("listening on {} (UDP)", server.local_addr()?);
    server.run(shutdown_signal()).await;
    Ok(())
}

/// Completes on Ctrl-C, or on SIGTERM, which systemd and Docker use to stop
/// services.
async fn shutdown_signal() {
    #[cfg(unix)]
    let terminated = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminated = std::future::pending::<()>();

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminated => {}
    }
}
