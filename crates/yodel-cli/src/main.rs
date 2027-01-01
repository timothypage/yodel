mod addr;
mod net;
mod screen;
mod voice;

use std::{io::ErrorKind, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use clap::Parser;
use jiff::tz::TimeZone;
use quinn::{Connection, ConnectionError, RecvStream, SendStream};
use tokio::{sync::mpsc, time::timeout};
use yodel_proto::{
    ClientMsg, LOBBY_ID, MAX_CHAT_BYTES, PROTO_VERSION, ServerMsg, User, read_msg, write_msg,
};

use addr::ServerAddr;
use screen::{Screen, sanitize};
use voice::Voice;

/// How long to wait for the server to answer `Hello`.
const WELCOME_TIMEOUT: Duration = Duration::from_secs(10);

/// How long to wait, after the last input, for the server to read it all.
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long to wait for a close to be sent or received.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// Terminal client for Yodel.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Name shown to other users
    #[arg(long)]
    nick: String,

    /// Text chat only: don't open the microphone or speakers
    #[arg(long)]
    no_audio: bool,

    /// Print how well each speaker is being received, every 5 seconds
    #[arg(long)]
    voice_stats: bool,

    /// Server to join, as host[:port]
    server: ServerAddr,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let (endpoint, connection) = net::connect(&args.server).await?;
    let (mut send, mut recv) = connection.open_bi().await?;
    let (user_id, users) = timeout(WELCOME_TIMEOUT, say_hello(&mut send, &mut recv, args.nick))
        .await
        .context("the server did not answer")??;
    let mut screen = Screen::new(TimeZone::system());
    println!("{}", screen.welcome(user_id, &users));

    let voice = if args.no_audio {
        Ok(Voice::disabled(&users))
    } else {
        Voice::start(connection.clone(), &users)
    };
    let result = match voice.map(Arc::new) {
        Ok(voice) => {
            if args.voice_stats {
                let voice = voice.clone();
                tokio::spawn(async move { voice.print_stats().await });
            }
            run(&connection, send, recv, screen, voice).await
        }
        Err(e) => Err(e),
    };

    // Exiting right after `close` would lose the goodbye, and others would see
    // us linger until the server's idle timeout.
    connection.close(0u8.into(), b"");
    let _ = timeout(CLOSE_TIMEOUT, endpoint.wait_idle()).await;
    result
}

/// Chats and talks until something ends the session.
async fn run(
    connection: &Connection,
    send: SendStream,
    mut recv: RecvStream,
    mut screen: Screen,
    voice: Arc<Voice>,
) -> Result<()> {
    if voice.is_enabled() {
        println!("* mic off — press Enter to talk");
    }

    // A task of its own, so that a paused terminal can't hold up the sound.
    tokio::spawn({
        let (voice, connection) = (voice.clone(), connection.clone());
        async move { voice.receive(&connection).await }
    });

    // Three ways to end: the server goes away, Ctrl-C, or end of input (Ctrl-D).
    tokio::select! {
        result = print_messages(&mut recv, &mut screen, &voice, connection) => result,
        _ = tokio::signal::ctrl_c() => Ok(()),
        () = async {
            send_lines(send, read_stdin(), &voice).await;
            voice.mute();
            // The server hangs up once it has read everything we sent, which
            // ends `print_messages`. Closing sooner could lose messages.
            tokio::time::sleep(QUIT_TIMEOUT).await;
        } => Ok(()),
    }
}

/// Prints messages until the connection ends. An ordinary goodbye is `Ok`.
async fn print_messages(
    recv: &mut RecvStream,
    screen: &mut Screen,
    voice: &Voice,
    connection: &Connection,
) -> Result<()> {
    let ended = loop {
        match read_msg(recv).await {
            Ok(Some(msg)) => {
                voice.observe(&msg);
                if let Some(line) = screen.render(msg) {
                    println!("{line}");
                }
            }
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        }
    };

    // The connection knows best why it ended. The stream can end just before
    // the connection does, so allow it a moment.
    match timeout(CLOSE_TIMEOUT, connection.closed()).await {
        Ok(ConnectionError::ApplicationClosed(close)) if close.reason.is_empty() => Ok(()),
        Ok(ConnectionError::ApplicationClosed(close)) => {
            let reason = String::from_utf8_lossy(&close.reason);
            bail!("disconnected: {}", sanitize(&reason))
        }
        Ok(ConnectionError::TimedOut) => bail!("disconnected: lost contact with the server"),
        Ok(other) => bail!("disconnected: {other}"),
        // Still connected, so the server sent something we couldn't read.
        Err(_) => ended,
    }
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

/// Sends each input line as chat, except that an empty line toggles the mic. Then finishes the stream, which tells the
/// server we are leaving. Stops quietly if the connection is lost,
/// because the receiving side reports that.
async fn send_lines(mut send: SendStream, mut lines: mpsc::Receiver<String>, voice: &Voice) {
    while let Some(text) = lines.recv().await {
        if text.is_empty()
            && let Some(line) = voice.toggle_mic()
        {
            println!("{line}");
        }
        if text.trim().is_empty() {
            continue;
        }
        if text.len() > MAX_CHAT_BYTES {
            eprintln!("* not sent: message is longer than {MAX_CHAT_BYTES} bytes");
            continue;
        }
        let msg = ClientMsg::Chat {
            channel_id: LOBBY_ID,
            text,
        };
        if write_msg(&mut send, &msg).await.is_err() {
            return;
        }
    }
    let _ = send.finish();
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
        Some(ServerMsg::Welcome { user_id, users, .. }) => Ok((user_id, users)),
        Some(ServerMsg::Rejected { reason }) => bail!("server refused: {}", sanitize(&reason)),
        Some(_) => bail!("unexpected reply from the server"),
        None => bail!("the server hung up without answering"),
    }
}
