use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

use quinn::{Connection, VarInt};
use tokio::sync::mpsc;
use tracing::warn;
use yodel_proto::{ServerMsg, User};

/// How many messages may wait for one client before we give up on it.
const QUEUE_SIZE: usize = 256;

/// QUIC close code for clients that can't keep up.
const CLOSE_TOO_SLOW: VarInt = VarInt::from_u32(3);

/// Everything shared between connections. Kept behind a std `Mutex`, which
/// must never be held across an `.await`.
#[derive(Default)]
pub struct ServerState {
    next_user_id: u64,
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
    /// Everyone here, in join order, including the new user.
    pub users: Vec<User>,
    /// Messages to send to this client.
    pub outgoing: mpsc::Receiver<ServerMsg>,
}

impl ServerState {
    /// Registers a user and tells everyone else.
    ///
    /// The announcement, registration, and roster all happen under one lock, so
    /// users joining at the same time each learn about the other exactly once.
    pub fn join(&mut self, nickname: String, connection: Connection) -> Joined {
        let user_id = self.next_user_id;
        self.next_user_id += 1;
        let user = User {
            id: user_id,
            nickname,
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
            users,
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

    /// Sends chat to everyone, including the author. The timestamp is taken
    /// under the lock, so it agrees with the order everyone sees.
    pub fn chat(&mut self, from: u64, text: String) {
        let ts_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        self.broadcast(&ServerMsg::Chat {
            from,
            text,
            ts_unix_ms,
        });
    }

    /// Queues a message for everyone without waiting. A client whose queue is
    /// full is removed and its connection closed, which ends its session task.
    /// Closing matters: that task is probably stuck writing to the client.
    fn broadcast(&mut self, msg: &ServerMsg) {
        self.sessions.retain(|user_id, session| {
            let queued = session.tx.try_send(msg.clone()).is_ok();
            if !queued {
                warn!(user_id, "client is too slow, disconnecting it");
                session.connection.close(CLOSE_TOO_SLOW, b"too slow");
            }
            queued
        });
    }
}
