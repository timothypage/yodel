//! Everything a Yodel client does apart from showing it: the connection, who is
//! where, and voice. It prints nothing; news arrives as [`Event`]s.

mod addr;
mod event;
mod net;
mod roster;
mod sanitize;
mod voice;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use quinn::{Connection, ConnectionError, Endpoint, RecvStream, SendStream};
use tokio::{sync::mpsc, time::timeout};
use yodel_proto::{
    ClientMsg, MAX_CHAT_BYTES, PROTO_VERSION, ServerMsg, read_msg, validate_channel_name, write_msg,
};

pub use addr::ServerAddr;
pub use event::{Event, Events};
pub use roster::Roster;
pub use sanitize::sanitize;
pub use voice::{MicState, SpeakerStats};

use event::EventSender;
use voice::Voice;

/// How long to wait for the server to answer `Hello`.
const WELCOME_TIMEOUT: Duration = Duration::from_secs(10);

/// How long to wait for a close to be sent or received.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// How many requests may wait to be sent before callers have to wait too.
const QUEUED_REQUESTS: usize = 16;

pub struct Connected {
    pub client: Client,
    /// Who and what was there when we joined. `events` has every change since.
    pub roster: Roster,
    pub events: Events,
}

/// A connection to a server. Dropping it disconnects, but only
/// [`close`](Self::close) makes sure that the server hears about it.
///
/// Requests are sent in the order they are made. They fail once the connection
/// is lost, and the events say why it was.
pub struct Client {
    endpoint: Endpoint,
    connection: Connection,
    /// `None` asks for the stream to be finished.
    requests: mpsc::Sender<Option<ClientMsg>>,
    /// Anything that changes the roster also sends its event and its request
    /// before unlocking it, so that all three agree on the order.
    roster: Arc<Mutex<Roster>>,
    voice: Arc<Voice>,
    events: EventSender,
}

/// Joins a server, without voice. Must be called within a tokio runtime.
pub async fn connect(server: &ServerAddr, nickname: String) -> Result<Connected> {
    let (endpoint, connection) = net::connect(server).await?;
    let (mut send, mut recv) = connection.open_bi().await?;
    let joined = timeout(WELCOME_TIMEOUT, say_hello(&mut send, &mut recv, nickname))
        .await
        .context("the server did not answer")??;

    let (events, events_rx) = event::channel();
    let roster = Arc::new(Mutex::new(joined.clone()));
    let voice = Arc::new(Voice::new(roster.clone()));
    let (requests, requests_rx) = mpsc::channel(QUEUED_REQUESTS);

    tokio::spawn(send_requests(send, requests_rx));
    tokio::spawn({
        let (voice, connection) = (voice.clone(), connection.clone());
        async move { voice.receive(&connection).await }
    });
    tokio::spawn({
        let (connection, voice) = (connection.clone(), voice.clone());
        let (roster, events) = (roster.clone(), events.clone());
        async move {
            let reason = receive(&connection, recv, &roster, &voice, &events).await;
            // The server may still be there, if it sent something unreadable.
            connection.close(0u8.into(), b"");
            voice.set_mic(false);
            events.finish(reason);
        }
    });

    Ok(Connected {
        client: Client {
            endpoint,
            connection,
            requests,
            roster,
            voice,
            events,
        },
        roster: joined,
        events: events_rx,
    })
}

impl Client {
    /// Opens the microphone and speakers, with the mic off. This blocks for a
    /// moment. Does nothing if voice has been started before.
    pub fn start_voice(&self) -> Result<()> {
        self.voice
            .start(self.connection.clone(), self.events.clone())
    }

    /// A copy of who is connected, where, and which channels there are.
    pub fn roster(&self) -> Roster {
        self.roster.lock().unwrap().clone()
    }

    /// Sends chat to any channel, whether or not we are in it.
    pub async fn send_chat(&self, channel_id: u64, text: String) -> Result<()> {
        ensure!(
            text.len() <= MAX_CHAT_BYTES,
            "message is longer than {MAX_CHAT_BYTES} bytes"
        );
        self.check_channel(channel_id)?;
        self.request(ClientMsg::Chat { channel_id, text }).await
    }

    /// Turns the mic off and moves us to a channel. Returns whether the mic was
    /// on.
    ///
    /// The move counts from now on, and not from when the server confirms it.
    pub async fn join(&self, channel_id: u64) -> Result<bool> {
        self.check_channel(channel_id)?;
        let place = self.requests.reserve().await.map_err(|_| disconnected())?;
        let mut roster = self.roster.lock().unwrap();
        if roster.channel_id() == channel_id {
            return Ok(false);
        }
        // Before moving, so that nobody there hears us by accident.
        let mic_was_on = self.voice.mute();
        self.voice.remove_speakers(roster.move_to(channel_id));
        self.events.send(Event::UserMoved {
            user: roster.me().clone(),
        });
        place.send(Some(ClientMsg::Join { channel_id }));
        Ok(mic_was_on)
    }

    /// Creates a channel, without moving to it. If the server refuses, that
    /// arrives as an [`Event::Error`].
    pub async fn create_channel(&self, name: &str) -> Result<()> {
        let name = validate_channel_name(name)?;
        self.request(ClientMsg::CreateChannel { name }).await
    }

    /// Asks for the newest messages with an ID below `before`, or the newest of
    /// all. Each request is answered by one [`Event::History`], in order.
    pub async fn get_history(
        &self,
        channel_id: u64,
        before: Option<u64>,
        limit: u16,
    ) -> Result<()> {
        self.check_channel(channel_id)?;
        self.request(ClientMsg::GetHistory {
            channel_id,
            before,
            limit,
        })
        .await
    }

    pub fn mic(&self) -> MicState {
        self.voice.mic()
    }

    /// Turns the mic on or off, if it works. Turning it on ends deafening, so
    /// that we never talk without hearing the answer. Returns its new state.
    pub fn set_mic(&self, on: bool) -> MicState {
        self.voice.set_mic(on)
    }

    pub fn is_deafened(&self) -> bool {
        self.voice.is_deafened()
    }

    /// Silences everyone and turns the mic off, or lets us hear them again, which
    /// leaves the mic off. Does nothing without voice.
    pub fn set_deafened(&self, deafened: bool) {
        self.voice.set_deafened(deafened);
    }

    /// How well we are hearing everyone in our channel who has spoken. Waits
    /// briefly for the audio thread.
    pub fn voice_stats(&self) -> Vec<SpeakerStats> {
        self.voice.stats()
    }

    /// Turns the mic off and lets the server know that we have nothing more to
    /// say. It hangs up once it has read everything sent before this.
    pub async fn finish(&self) {
        self.voice.mute();
        // Fails only if that has already happened.
        let _ = self.requests.send(None).await;
    }

    /// Disconnects at once, and waits briefly for the goodbye to go out.
    /// Otherwise others would see us linger until the server's idle timeout.
    pub async fn close(&self) {
        self.connection.close(0u8.into(), b"");
        let _ = timeout(CLOSE_TIMEOUT, self.endpoint.wait_idle()).await;
    }

    async fn request(&self, msg: ClientMsg) -> Result<()> {
        let sent = self.requests.send(Some(msg)).await;
        sent.map_err(|_| disconnected())
    }

    /// The server hangs up on clients that name a channel it doesn't have.
    fn check_channel(&self, channel_id: u64) -> Result<()> {
        let roster = self.roster.lock().unwrap();
        ensure!(roster.has_channel(channel_id), "there is no such channel");
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // The tasks hold the connection too, so it wouldn't close by itself.
        self.connection.close(0u8.into(), b"");
    }
}

fn disconnected() -> anyhow::Error {
    anyhow!("not connected")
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

/// Sends requests until asked to finish, or until the connection is lost, which
/// `receive` reports.
async fn send_requests(mut send: SendStream, mut requests: mpsc::Receiver<Option<ClientMsg>>) {
    while let Some(Some(msg)) = requests.recv().await {
        if write_msg(&mut send, &msg).await.is_err() {
            return;
        }
    }
    let _ = send.finish();
}

/// Passes on news until the connection ends. Returns why it did, or `None` for
/// an ordinary goodbye.
async fn receive(
    connection: &Connection,
    mut recv: RecvStream,
    roster: &Mutex<Roster>,
    voice: &Voice,
    events: &EventSender,
) -> Option<String> {
    let ended = loop {
        match read_msg(&mut recv).await {
            Ok(Some(msg)) => {
                let mut roster = roster.lock().unwrap();
                let (event, silenced) = roster.apply(msg);
                voice.remove_speakers(silenced);
                if let Some(event) = event {
                    events.send(event);
                }
            }
            Ok(None) => break None,
            Err(e) => break Some(format!("{e:#}")),
        }
    };

    // The connection knows best why it ended. The stream can end just before
    // the connection does, so allow it a moment.
    match timeout(CLOSE_TIMEOUT, connection.closed()).await {
        Ok(ConnectionError::LocallyClosed) => None,
        Ok(ConnectionError::ApplicationClosed(close)) if close.reason.is_empty() => None,
        Ok(ConnectionError::ApplicationClosed(close)) => {
            Some(sanitize(&String::from_utf8_lossy(&close.reason)))
        }
        Ok(ConnectionError::TimedOut) => Some("lost contact with the server".into()),
        Ok(other) => Some(other.to_string()),
        // Still connected, so the server sent something we couldn't read.
        Err(_) => ended,
    }
}
