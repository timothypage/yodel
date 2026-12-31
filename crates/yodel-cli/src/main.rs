mod addr;
mod net;

use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Parser;
use quinn::{RecvStream, SendStream};
use tokio::time::timeout;
use yodel_proto::{ClientMsg, PROTO_VERSION, ServerMsg, User, read_msg, write_msg};

use addr::ServerAddr;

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
    print_roster(user_id, &users);

    while let Some(msg) = read_msg(&mut recv).await.context("disconnected")? {
        // Chat and leaves arrive with the next tasks.
        if let ServerMsg::UserJoined { user } = msg {
            println!("* {} joined", user.nickname);
        }
    }
    println!("* server closed the connection");
    Ok(())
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
        Some(ServerMsg::Rejected { reason }) => bail!("server refused: {reason}"),
        Some(_) => bail!("unexpected reply from the server"),
        None => bail!("the server hung up without answering"),
    }
}

fn print_roster(user_id: u64, users: &[User]) {
    // The server may have changed our nickname, so show the final one.
    let (me, others): (Vec<_>, Vec<_>) = users.iter().partition(|u| u.id == user_id);
    if let Some(me) = me.first() {
        println!("* connected as {}", me.nickname);
    }
    if others.is_empty() {
        println!("* nobody else is here yet");
    } else {
        let names: Vec<_> = others.iter().map(|u| u.nickname.as_str()).collect();
        println!("* also here: {}", names.join(", "));
    }
}
