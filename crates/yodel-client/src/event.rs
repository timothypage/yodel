use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use yodel_proto::{Channel, Message, User};

/// Something that happened, in order. Names and reasons are safe to print, but
/// chat is exactly as the server sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    UserJoined {
        user: User,
    },
    /// As they were just before they left.
    UserLeft {
        user: User,
    },
    /// `user` is already in the new channel. Our own moves are reported when we
    /// ask for them, not when the server confirms them.
    UserMoved {
        user: User,
    },
    ChannelCreated {
        channel: Channel,
    },
    /// From any channel, and including our own.
    Chat {
        message: Message,
    },
    /// The answer to a history request. If that failed, this follows an `Error`,
    /// with no messages and `more` set.
    History {
        channel_id: u64,
        /// Oldest first.
        messages: Vec<Message>,
        /// Whether the channel has messages older than these.
        more: bool,
    },
    /// The server couldn't do something we asked for.
    Error {
        reason: String,
    },
    /// Someone in our channel started or stopped talking. `user_id` is ours when
    /// it is our mic. Everyone who started also stops, but for someone who has
    /// just left, that can come after the news that they did.
    Talking {
        user_id: u64,
        talking: bool,
    },
    /// Voice won't come back until we reconnect.
    VoiceFailed {
        reason: String,
    },
    /// Always the last event. Without a reason, it was an ordinary goodbye.
    Disconnected {
        reason: Option<String>,
    },
}

/// Events wait here for as long as it takes, so that a slow reader, such as a
/// paused terminal, never holds up voice.
pub struct Events(mpsc::UnboundedReceiver<Event>);

impl Events {
    /// Returns `None` once `Disconnected` has been returned.
    pub async fn next(&mut self) -> Option<Event> {
        self.0.recv().await
    }
}

/// Becomes `None` after the last event.
#[derive(Clone)]
pub struct EventSender(Arc<Mutex<Option<mpsc::UnboundedSender<Event>>>>);

pub fn channel() -> (EventSender, Events) {
    let (tx, rx) = mpsc::unbounded_channel();
    (EventSender(Arc::new(Mutex::new(Some(tx)))), Events(rx))
}

impl EventSender {
    /// Does nothing once disconnected.
    pub fn send(&self, event: Event) {
        if let Some(tx) = &*self.0.lock().unwrap() {
            let _ = tx.send(event);
        }
    }

    pub fn finish(&self, reason: Option<String>) {
        if let Some(tx) = self.0.lock().unwrap().take() {
            let _ = tx.send(Event::Disconnected { reason });
        }
    }
}
