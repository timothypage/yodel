mod history;
mod input;
mod screen;

use std::{future::pending, io::ErrorKind, sync::Mutex, time::Duration};

use anyhow::{Context, Result, bail};
use clap::Parser;
use jiff::tz::TimeZone;
use tokio::sync::mpsc;
use yodel_client::{Client, Connected, Event, Events, MicState, ServerAddr, sanitize};
use yodel_proto::MAX_CHAT_BYTES;

use history::{History, PageRequest};
use input::Input;
use screen::Screen;

/// How long to wait, after the last input, for the server to read it all.
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

const STATS_INTERVAL: Duration = Duration::from_secs(5);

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

    let Connected {
        client,
        roster,
        events,
    } = yodel_client::connect(&args.server, args.nick).await?;
    // From here on others can see us, so Ctrl-C must say goodbye.
    let interrupted = interrupted()?;
    println!("{}", screen::welcome(&roster));

    let started = if args.no_audio {
        Ok(())
    } else {
        client
            .start_voice()
            .context("could not start audio (use --no-audio for text chat only)")
    };
    let result = match started {
        Ok(()) => tokio::select! {
            result = run(&client, events) => result,
            () = print_stats(&client, args.voice_stats) => Ok(()),
            () = interrupted => Ok(()),
        },
        Err(e) => Err(e),
    };
    client.close().await;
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
async fn run(client: &Client, mut events: Events) -> Result<()> {
    if client.mic() != MicState::Unavailable {
        println!("* mic off — press Enter to talk");
    }

    let mut history = History::default();
    let request = history.enter(client.roster().channel_id());
    let history = Mutex::new(history);
    // If this fails, `print_events` reports why.
    let _ = get_history(client, request).await;

    tokio::select! {
        result = print_events(client, &mut events, &history) => result,
        () = async {
            // Stops early if the connection is lost, which `print_events` reports.
            let _ = handle_input(client, read_stdin(), &history).await;
            client.finish().await;
            // The server hangs up once it has read everything we sent, which
            // ends `print_events`. Closing sooner could lose messages.
            tokio::time::sleep(QUIT_TIMEOUT).await;
        } => Ok(()),
    }
}

/// Prints news until the connection ends. An ordinary goodbye is `Ok`.
async fn print_events(
    client: &Client,
    events: &mut Events,
    history: &Mutex<History>,
) -> Result<()> {
    let mut screen = Screen::new(TimeZone::system());
    while let Some(event) = events.next().await {
        match event {
            Event::Chat { message } => {
                let message = history.lock().unwrap().live(message);
                print_lines(screen.chat(message));
            }
            Event::History { messages, more, .. } => {
                let messages = history.lock().unwrap().page(messages, more);
                print_lines(screen.chat(messages));
            }
            Event::VoiceFailed { reason } => {
                eprintln!("* voice stopped: {reason}");
                eprintln!("* text chat still works; restart yodel-cli to get voice back");
            }
            Event::Disconnected {
                reason: Some(reason),
            } => bail!("disconnected: {reason}"),
            event => print_lines(screen.render(&event, &client.roster())),
        }
    }
    Ok(())
}

/// Prints a line about each speaker every few seconds, forever. Does nothing,
/// also forever, if not enabled.
async fn print_stats(client: &Client, enabled: bool) {
    if !enabled {
        return pending().await;
    }
    loop {
        tokio::time::sleep(STATS_INTERVAL).await;
        for speaker in client.voice_stats() {
            let j = speaker.jitter;
            eprintln!(
                "* {}: received {}, lost {}, late {}, skipped {}, depth {}, underruns {}",
                speaker.nickname, j.received, j.lost, j.late, j.skipped, j.depth, speaker.underruns
            );
        }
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

/// Carries out each input line until input ends. Fails only if the connection is
/// lost.
async fn handle_input(
    client: &Client,
    mut lines: mpsc::Receiver<String>,
    history: &Mutex<History>,
) -> Result<()> {
    while let Some(line) = lines.recv().await {
        match input::parse(&line) {
            Input::Chat(text) if text.len() > MAX_CHAT_BYTES => {
                eprintln!("* not sent: message is longer than {MAX_CHAT_BYTES} bytes");
            }
            Input::Chat(text) => {
                let channel_id = client.roster().channel_id();
                client.send_chat(channel_id, text.to_string()).await?;
            }
            Input::ToggleMic => toggle_mic(client),
            Input::Channels => println!("{}", screen::channels(&client.roster())),
            Input::Join(name) => join(client, &name, history).await?,
            Input::Create(name) => client.create_channel(&name).await?,
            Input::History => {
                let request = history.lock().unwrap().older();
                match request {
                    Ok(request) => get_history(client, request).await?,
                    Err(reason) => println!("* {reason}"),
                }
            }
            Input::Help => println!("{}", input::HELP),
            Input::Nothing => {}
            Input::Invalid(reason) => eprintln!("* {}", sanitize(&reason)),
        }
    }
    Ok(())
}

fn toggle_mic(client: &Client) {
    let on = client.mic() != MicState::On;
    match client.set_mic(on) {
        MicState::Unavailable => {}
        MicState::Failed => println!("* voice has stopped; restart yodel-cli to get it back"),
        MicState::On => println!("* mic ON — press Enter to mute"),
        MicState::Off => println!("* mic off"),
    }
}

/// Moves us to a channel and asks for its chat. A line typed right after this
/// goes to the new channel.
async fn join(client: &Client, name: &str, history: &Mutex<History>) -> Result<()> {
    let roster = client.roster();
    let Some(channel_id) = roster.find_channel(name) else {
        eprintln!("* there is no #{name} (see /channels, or /create it)");
        return Ok(());
    };
    if channel_id == roster.channel_id() {
        println!("* you are already in #{name}");
        return Ok(());
    }
    // First, so that chat from the old channel stops before we say we moved.
    let request = history.lock().unwrap().enter(channel_id);
    if client.join(channel_id).await? {
        println!("* mic off");
    }
    println!("* you are in #{name}");
    get_history(client, request).await
}

async fn get_history(client: &Client, request: PageRequest) -> Result<()> {
    let PageRequest {
        channel_id,
        before,
        limit,
    } = request;
    client.get_history(channel_id, before, limit).await
}
