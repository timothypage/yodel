use serde::{Deserialize, Serialize};

// postcard identifies enum variants by position and struct fields by order, so
// reordering anything in this file is a breaking protocol change.

/// Client → server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// First message on the control stream. Must stay the first variant, with
    /// `proto_version` as its first field, so that servers can still read the
    /// version sent by newer or older clients.
    Hello {
        proto_version: u16,
        nickname: String,
    },
    Chat {
        text: String,
    },
}

/// Server → client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMsg {
    /// Reply to `Hello`. `users` is everyone here, including the new user, who
    /// can look up `user_id` to learn their final nickname.
    Welcome {
        user_id: u64,
        users: Vec<User>,
    },
    /// `Hello` was refused (version mismatch, invalid nickname).
    Rejected {
        reason: String,
    },
    /// Sent to everyone, including the author.
    Chat {
        from: u64,
        text: String,
        ts_unix_ms: u64,
    },
    UserJoined {
        user: User,
    },
    UserLeft {
        user_id: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    /// Assigned by the server, valid for this session only.
    pub id: u64,
    pub nickname: String,
}
