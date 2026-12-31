mod addr;
mod net;
mod screen;

use std::{io::ErrorKind, time::Duration};

use anyhow::{Context, Result, bail};
use clap::Parser;
use jiff::tz::TimeZone;
use quinn::{RecvStream, SendStream};
use tokio::{sync::mpsc, time::timeout};
use yodel_proto::{ClientMsg, MAX_CHAT_BYTES, PROTO_VERSION, ServerMsg, User, read_msg, write_msg};

use addr::ServerAddr;
use screen::{Screen, sanitize};

/// How long to wait for the server to answer `Hello`.
const WELCOME_TIMEOUT: Duration = Duration::from_secs(10);

/// Terminal client for Yodel.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Name shown to other users
    #[arg(long)]
    nick: String,

    /// Server to join, as host[:port]
    server: ServerAddr,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let (_endpoint, connection) = net::connect(&args.server).await?;
    let (mut send, mut recv) = connection.open_bi().await?;
    let (user_id, users) = timeout(WELCOME_TIMEOUT, say_hello(&mut send, &mut recv, args.nick))
        .await
        .context("the server did not answer")??;
    let mut screen = Screen::new(TimeZone::system());
    println!("{}", screen.welcome(user_id, &users));

    tokio::spawn(send_lines(send, read_stdin()));
    while let Some(msg) = read_msg(&mut recv).await.context("disconnected")? {
        if let Some(line) = screen.render(msg) {
            println!("{line}");
        }
    }
    println!("* server closed the connection");
    Ok(())
}

/// Reads stdin on a plain thread. Tokio's own stdin would keep the program from
/// exiting until the user pressed Enter, because the blocked read can't be
/// cancelled.
fn read_stdin() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel(16);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let line = match line {
                Ok(line) => line,
                Err(e) if e.kind() == ErrorKind::InvalidData => {
                    eprintln!("* not sent: input is not valid UTF-8");
                    continue;
                }
                Err(e) => {
                    eprintln!("* could not read input: {e}");
                    break;
                }
            };
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// Sends each input line as chat. Stops quietly if the connection is lost,
/// because the receiving side reports that.
async fn send_lines(mut send: SendStream, mut lines: mpsc::Receiver<String>) {
    while let Some(text) = lines.recv().await {
        if text.trim().is_empty() {
            continue;
        }
        if text.len() > MAX_CHAT_BYTES {
            eprintln!("* not sent: message is longer than {MAX_CHAT_BYTES} bytes");
            continue;
        }
        if write_msg(&mut send, &ClientMsg::Chat { text })
            .await
            .is_err()
        {
            return;
        }
    }
    // Input ended, but we may still be reading. Dropping `send` would finish
    // the stream, which the server treats as leaving.
    std::future::pending::<()>().await;
}

/// Returns our user ID and everyone present, including us.
async fn say_hello(
    send: &mut SendStream,
    recv: &mut RecvStream,
    nickname: String,
) -> Result<(u64, Vec<User>)> {
    let hello = ClientMsg::Hello {
        proto_version: PROTO_VERSION,
        nickname,
    };
    write_msg(send, &hello).await?;
    match read_msg(recv).await? {
        Some(ServerMsg::Welcome { user_id, users }) => Ok((user_id, users)),
        Some(ServerMsg::Rejected { reason }) => bail!("server refused: {}", sanitize(&reason)),
        Some(_) => bail!("unexpected reply from the server"),
        None => bail!("the server hung up without answering"),
    }
}
