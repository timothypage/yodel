use std::collections::HashMap;

use yodel_proto::User;

/// Everything shared between connections. Kept behind a std `Mutex`, which
/// must never be held across an `.await`.
#[derive(Default)]
pub struct ServerState {
    next_user_id: u64,
    sessions: HashMap<u64, SessionHandle>,
}

struct SessionHandle {
    user: User,
}

impl ServerState {
    /// Registers a user. Returns their ID and the roster, including them.
    pub fn join(&mut self, nickname: String) -> (u64, Vec<User>) {
        let id = self.next_user_id;
        self.next_user_id += 1;

        let user = User { id, nickname };
        self.sessions.insert(id, SessionHandle { user });

        let mut users: Vec<User> = self.sessions.values().map(|s| s.user.clone()).collect();
        users.sort_by_key(|u| u.id); // join order; HashMap order is random
        (id, users)
    }

    pub fn leave(&mut self, user_id: u64) {
        self.sessions.remove(&user_id);
    }
}
