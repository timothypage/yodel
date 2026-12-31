use std::collections::HashMap;

use tokio::sync::mpsc;
use yodel_proto::{ServerMsg, User};

/// How many messages may wait for one client before we give up on it.
const QUEUE_SIZE: usize = 256;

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
}

/// What a new session needs to get going.
pub struct Joined {
    pub user_id: u64,
    /// Everyone here, in join order, including the new user.
    pub users: Vec<User>,
    /// Messages to send to this client. Ends if the client falls too far behind.
    pub outgoing: mpsc::Receiver<ServerMsg>,
}

impl ServerState {
    /// Registers a user and tells everyone else.
    ///
    /// The announcement, registration, and roster all happen under one lock, so
    /// users joining at the same time each learn about the other exactly once.
    pub fn join(&mut self, nickname: String) -> Joined {
        let user_id = self.next_user_id;
        self.next_user_id += 1;
        let user = User {
            id: user_id,
            nickname,
        };

        // Not registered yet, so the new user doesn't get their own join.
        self.broadcast(&ServerMsg::UserJoined { user: user.clone() });

        let (tx, outgoing) = mpsc::channel(QUEUE_SIZE);
        self.sessions.insert(user_id, SessionHandle { user, tx });

        let mut users: Vec<User> = self.sessions.values().map(|s| s.user.clone()).collect();
        users.sort_by_key(|u| u.id); // HashMap order is random
        Joined {
            user_id,
            users,
            outgoing,
        }
    }

    pub fn leave(&mut self, user_id: u64) {
        self.sessions.remove(&user_id);
    }

    /// Queues a message for everyone without waiting. A client whose queue is
    /// full is removed; that drops its sender, which ends its session task.
    fn broadcast(&mut self, msg: &ServerMsg) {
        self.sessions
            .retain(|_, session| session.tx.try_send(msg.clone()).is_ok());
    }
}
