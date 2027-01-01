use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use quinn::{Connection, VarInt};
use tokio::sync::mpsc;
use tracing::warn;
use yodel_proto::{
    Channel, LOBBY_ID, MAX_NICKNAME_CHARS, Message, RelayedVoice, ServerMsg, User, VoiceFrame,
};

use crate::storage::{Storage, Stored};

/// How many messages may wait for one client before we give up on it.
const QUEUE_SIZE: usize = 256;

/// QUIC close code for clients that can't keep up.
const CLOSE_TOO_SLOW: VarInt = VarInt::from_u32(3);

/// Everything shared between connections. Kept behind a std `Mutex`, which
/// must never be held across an `.await`.
pub struct ServerState {
    storage: Storage,
    channels: Vec<Channel>,
    next_user_id: u64,
    last_message_id: u64,
    sessions: HashMap<u64, SessionHandle>,
}

struct SessionHandle {
    user: User,
    tx: mpsc::Sender<ServerMsg>,
    connection: Connection,
}

/// What a new session needs to get going.
pub struct Joined {
    pub user_id: u64,
    /// The final nickname, which may differ from the requested one.
    pub nickname: String,
    /// Everyone here, in join order, including the new user.
    pub users: Vec<User>,
    pub channels: Vec<Channel>,
    /// Messages to send to this client.
    pub outgoing: mpsc::Receiver<ServerMsg>,
}

impl ServerState {
    pub fn new(storage: Storage, stored: Stored) -> Self {
        Self {
            storage,
            channels: stored.channels,
            next_user_id: 0,
            last_message_id: stored.last_message_id,
            sessions: HashMap::new(),
        }
    }

    pub fn has_channel(&self, channel_id: u64) -> bool {
        self.channels.iter().any(|c| c.id == channel_id)
    }

    /// Registers a user and tells everyone else. If the nickname is taken, the
    /// user gets a numbered one instead.
    ///
    /// The announcement, registration, and roster all happen under one lock, so
    /// users joining at the same time each learn about the other exactly once.
    pub fn join(&mut self, nickname: String, connection: Connection) -> Joined {
        let user_id = self.next_user_id;
        self.next_user_id += 1;
        let nickname = unique_nickname(&nickname, |name| {
            self.sessions.values().any(|s| s.user.nickname == name)
        });
        let user = User {
            id: user_id,
            nickname: nickname.clone(),
            channel_id: LOBBY_ID,
        };

        // Not registered yet, so the new user doesn't get their own join.
        self.broadcast(&ServerMsg::UserJoined { user: user.clone() });

        let (tx, outgoing) = mpsc::channel(QUEUE_SIZE);
        let session = SessionHandle {
            user,
            tx,
            connection,
        };
        self.sessions.insert(user_id, session);

        let mut users: Vec<User> = self.sessions.values().map(|s| s.user.clone()).collect();
        users.sort_by_key(|u| u.id); // HashMap order is random
        Joined {
            user_id,
            nickname,
            users,
            channels: self.channels.clone(),
            outgoing,
        }
    }

    /// Unregisters a user and tells everyone else. Each session calls this
    /// exactly once, however it ended, so others hear about it exactly once.
    /// The user may already be gone, if `broadcast` removed them.
    pub fn leave(&mut self, user_id: u64) {
        self.sessions.remove(&user_id);
        self.broadcast(&ServerMsg::UserLeft { user_id });
    }

    /// Sends chat to everyone, including the author, and queues it to be saved.
    /// If the disk is too far behind, the author gets an error instead. The ID and timestamp are
    /// taken under the lock, so they agree with the order everyone sees.
    pub fn chat(&mut self, from: u64, channel_id: u64, text: String) {
        let Some(session) = self.sessions.get(&from) else {
            return; // just removed for being too slow
        };
        let author = session.user.nickname.clone();
        let Some(reservation) = self.storage.try_reserve() else {
            warn!("storage can't keep up, refusing chat");
            let reason = "not sent: the server can't save messages right now".to_string();
            self.send_to(from, ServerMsg::Error { reason });
            return;
        };
        let ts_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        self.last_message_id += 1;
        let message = Message {
            id: self.last_message_id,
            channel_id,
            author,
            text,
            ts_unix_ms,
        };
        reservation.save(message.clone());
        self.broadcast(&ServerMsg::Chat { message });
    }

    /// Relays voice to everyone but the speaker. Never waits: if a listener's
    /// network is behind, QUIC drops their oldest voice datagrams.
    pub fn voice(&self, from: u64, frame: VoiceFrame) -> Result<()> {
        let datagram = RelayedVoice { from, frame }.encode()?;
        for (user_id, session) in &self.sessions {
            if *user_id != from {
                // Voice is disposable, and a dead connection is cleaned up by
                // its own session.
                let _ = session.connection.send_datagram(datagram.clone().into());
            }
        }
        Ok(())
    }

    /// Queues a message for everyone without waiting.
    fn broadcast(&mut self, msg: &ServerMsg) {
        self.sessions
            .retain(|_, session| session.queue(msg.clone()));
    }

    /// Queues a message for one user without waiting.
    pub fn send_to(&mut self, user_id: u64, msg: ServerMsg) {
        if let Some(session) = self.sessions.get(&user_id)
            && !session.queue(msg)
        {
            self.sessions.remove(&user_id);
        }
    }
}

impl SessionHandle {
    /// Returns false if the queue is full, in which case the session must be
    /// removed. This closes its connection, which ends its session task. Closing
    /// matters: that task is probably stuck writing to the client.
    #[must_use]
    fn queue(&self, msg: ServerMsg) -> bool {
        let queued = self.tx.try_send(msg).is_ok();
        if !queued {
            warn!(
                user_id = self.user.id,
                "client is too slow, disconnecting it"
            );
            self.connection.close(CLOSE_TOO_SLOW, b"too slow");
        }
        queued
    }
}

/// Returns `wanted`, or the first free one of `wanted-2`, `wanted-3`, and so on.
/// Long names are shortened to make room for the number.
fn unique_nickname(wanted: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let mut candidate = wanted.to_string();
    let mut n = 2;
    while is_taken(&candidate) {
        let suffix = format!("-{n}");
        let room = MAX_NICKNAME_CHARS - suffix.len();
        let base: String = wanted.chars().take(room).collect();
        candidate = format!("{}{suffix}", base.trim_end());
        n += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use yodel_proto::validate_nickname;

    use super::*;

    fn unique(wanted: &str, taken: &[&str]) -> String {
        unique_nickname(wanted, |name| taken.contains(&name))
    }

    #[test]
    fn numbers_taken_nicknames() {
        assert_eq!(unique("tim", &["nova"]), "tim");
        assert_eq!(unique("tim", &["tim"]), "tim-2");
        assert_eq!(unique("tim", &["tim", "tim-2"]), "tim-3");
        assert_eq!(unique("tim", &["tim", "tim-3"]), "tim-2");
        assert_eq!(unique("tim-2", &["tim-2"]), "tim-2-2");
    }

    #[test]
    fn numbered_nicknames_stay_within_the_limit() {
        let long = "é".repeat(MAX_NICKNAME_CHARS);
        let numbered = unique(&long, &[&long]);
        assert_eq!(
            numbered,
            format!("{}-2", "é".repeat(MAX_NICKNAME_CHARS - 2))
        );
        assert_eq!(validate_nickname(&numbered).unwrap(), numbered);
    }
}
