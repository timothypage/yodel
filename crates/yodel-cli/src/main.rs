mod addr;
mod history;
mod input;
mod net;
mod roster;
mod screen;
mod voice;

use std::{
    io::ErrorKind,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use jiff::tz::TimeZone;
use quinn::{Connection, ConnectionError, RecvStream, SendStream};
use tokio::{sync::mpsc, time::timeout};
use yodel_proto::{ClientMsg, MAX_CHAT_BYTES, PROTO_VERSION, ServerMsg, read_msg, write_msg};

use addr::ServerAddr;
use history::History;
use input::Input;
use roster::Roster;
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
    let roster = timeout(WELCOME_TIMEOUT, say_hello(&mut send, &mut recv, args.nick))
        .await
        .context("the server did not answer")??;
    // From here on others can see us, so Ctrl-C must say goodbye.
    let interrupted = interrupted()?;
    let screen = Screen::new(TimeZone::system());
    println!("{}", screen::welcome(&roster));
    let roster = Arc::new(Mutex::new(roster));

    let voice = if args.no_audio {
        Ok(Voice::disabled(roster.clone()))
    } else {
        Voice::start(connection.clone(), roster.clone())
    };
    let result = match voice.map(Arc::new) {
        Ok(voice) => {
            if args.voice_stats {
                let voice = voice.clone();
                tokio::spawn(async move { voice.print_stats().await });
            }
            tokio::select! {
                result = run(&connection, send, recv, screen, voice, &roster) => result,
                () = interrupted => Ok(()),
            }
        }
        Err(e) => Err(e),
    };

    // Exiting right after `close` would lose the goodbye, and others would see
    // us linger until the server's idle timeout.
    connection.close(0u8.into(), b"");
    let _ = timeout(CLOSE_TIMEOUT, endpoint.wait_idle()).await;
    result
}

/// Starts listening for Ctrl-C right away, unlike `tokio::signal::ctrl_c`, which
/// waits until it is first polled. The result completes on Ctrl-C.
fn interrupted() -> Result<impl Future<Output = ()>> {
    #[cfg(unix)]
    let mut signal = {
        use tokio::signal::unix::{SignalKind, signal};
        signal(SignalKind::interrupt())?
    };
    #[cfg(windows)]
    let mut signal = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        signal.recv().await;
    })
}

/// Chats and talks until the server goes away or input ends (Ctrl-D).
async fn run(
    connection: &Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    mut screen: Screen,
    voice: Arc<Voice>,
    roster: &Mutex<Roster>,
) -> Result<()> {
    if voice.is_enabled() {
        println!("* mic off — press Enter to talk");
    }

    // A task of its own, so that a paused terminal can't hold up the sound.
    tokio::spawn({
        let (voice, connection) = (voice.clone(), connection.clone());
        async move { voice.receive(&connection).await }
    });

    let mut history = History::default();
    let request = history.enter(roster.lock().unwrap().channel_id());
    let history = Mutex::new(history);
    // If this fails, `print_messages` reports why.
    let _ = write_msg(&mut send, &request).await;

    tokio::select! {
        result = print_messages(&mut recv, &mut screen, &voice, roster, &history, connection) => result,
        () = async {
            handle_input(send, read_stdin(), &voice, roster, &history).await;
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
    roster: &Mutex<Roster>,
    history: &Mutex<History>,
    connection: &Connection,
) -> Result<()> {
    let ended = loop {
        match read_msg(recv).await {
            Ok(Some(ServerMsg::Chat { message })) => {
                let message = history.lock().unwrap().live(message);
                print_lines(screen.chat(message));
            }
            Ok(Some(ServerMsg::History { messages, more, .. })) => {
                let messages = history.lock().unwrap().page(messages, more);
                print_lines(screen.chat(messages));
            }
            Ok(Some(msg)) => {
                let line = screen.render(&msg, &roster.lock().unwrap());
                voice.observe(&msg);
                print_lines(line);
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

fn print_lines(lines: impl IntoIterator<Item = String>) {
    for line in lines {
        println!("{line}");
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

/// Carries out each input line until input ends. Then finishes the stream, which
/// tells the server we are leaving. Stops quietly if the connection is lost,
/// because the receiving side reports that.
async fn handle_input(
    mut send: SendStream,
    mut lines: mpsc::Receiver<String>,
    voice: &Voice,
    roster: &Mutex<Roster>,
    history: &Mutex<History>,
) {
    while let Some(line) = lines.recv().await {
        let msgs = match input::parse(&line) {
            Input::Chat(text) if text.len() > MAX_CHAT_BYTES => {
                eprintln!("* not sent: message is longer than {MAX_CHAT_BYTES} bytes");
                vec![]
            }
            Input::Chat(text) => vec![ClientMsg::Chat {
                channel_id: roster.lock().unwrap().channel_id(),
                text: text.to_string(),
            }],
            Input::ToggleMic => {
                if let Some(line) = voice.toggle_mic() {
                    println!("{line}");
                }
                vec![]
            }
            Input::Channels => {
                let list = roster.lock().unwrap().list();
                println!("{list}");
                vec![]
            }
            Input::Join(name) => join(&name, voice, roster, history),
            Input::Create(name) => vec![ClientMsg::CreateChannel { name }],
            Input::History => {
                let request = history.lock().unwrap().older();
                match request {
                    Ok(request) => vec![request],
                    Err(reason) => {
                        println!("* {reason}");
                        vec![]
                    }
                }
            }
            Input::Help => {
                println!("{}", input::HELP);
                vec![]
            }
            Input::Nothing => vec![],
            Input::Invalid(reason) => {
                eprintln!("* {}", sanitize(&reason));
                vec![]
            }
        };
        for msg in msgs {
            if write_msg(&mut send, &msg).await.is_err() {
                return;
            }
        }
    }
    let _ = send.finish();
}

/// Moves us to a channel, and returns the requests to send. We don't wait for the
/// server to confirm, so that a line typed right after this goes to the new
/// channel.
fn join(
    name: &str,
    voice: &Voice,
    roster: &Mutex<Roster>,
    history: &Mutex<History>,
) -> Vec<ClientMsg> {
    let (found, current) = {
        let roster = roster.lock().unwrap();
        (roster.find_channel(name), roster.channel_id())
    };
    let Some(channel_id) = found else {
        eprintln!("* there is no #{name} (see /channels, or /create it)");
        return vec![];
    };
    if channel_id == current {
        println!("* you are already in #{name}");
        return vec![];
    }
    // Before moving, so that nobody there hears us by accident.
    if voice.mute() {
        println!("* mic off");
    }
    voice.move_to(channel_id);
    let request = history.lock().unwrap().enter(channel_id);
    println!("* you are in #{name}");
    vec![ClientMsg::Join { channel_id }, request]
}

/// Returns everyone present, including us, and the channels.
async fn say_hello(
    send: &mut SendStream,
    recv: &mut RecvStream,
    nickname: String,
) -> Result<Roster> {
    let hello = ClientMsg::Hello {
        proto_version: PROTO_VERSION,
        nickname,
    };
    write_msg(send, &hello).await?;
    match read_msg(recv).await? {
        Some(ServerMsg::Welcome {
            user_id,
            users,
            channels,
        }) => {
            // The roster relies on this.
            ensure!(
                users.iter().any(|u| u.id == user_id),
                "the server left us out of its user list"
            );
            Ok(Roster::new(user_id, users, channels))
        }
        Some(ServerMsg::Rejected { reason }) => bail!("server refused: {}", sanitize(&reason)),
        Some(_) => bail!("unexpected reply from the server"),
        None => bail!("the server hung up without answering"),
    }
}
