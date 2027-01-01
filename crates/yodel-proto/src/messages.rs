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
    /// The author doesn't have to be in the channel.
    Chat {
        channel_id: u64,
        text: String,
    },
    /// Move to a channel, to talk and listen there.
    Join {
        channel_id: u64,
    },
    CreateChannel {
        name: String,
    },
    /// Asks for the newest messages with an ID below `before`, or the newest of
    /// all. The server may send fewer than `limit`.
    GetHistory {
        channel_id: u64,
        before: Option<u64>,
        limit: u16,
    },
}

/// Server → client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMsg {
    /// Reply to `Hello`. `users` is everyone here, including the new user, who
    /// can look up `user_id` to learn their final nickname and their channel.
    Welcome {
        user_id: u64,
        users: Vec<User>,
        channels: Vec<Channel>,
    },
    /// `Hello` was refused (version mismatch, invalid nickname). Must stay the
    /// second variant, with only this field, so that clients of any version can
    /// show the reason.
    Rejected {
        reason: String,
    },
    /// Sent to everyone, including the author, whatever channel they are in.
    Chat {
        message: Message,
    },
    UserJoined {
        user: User,
    },
    UserLeft {
        user_id: u64,
    },
    /// Sent to everyone, including the user who moved.
    UserMoved {
        user_id: u64,
        channel_id: u64,
    },
    ChannelCreated {
        channel: Channel,
    },
    /// Reply to `GetHistory`. Each request gets exactly one, in order. If it
    /// failed, this follows an `Error`, with no messages and `more` set.
    History {
        channel_id: u64,
        /// Oldest first.
        messages: Vec<Message>,
        /// Whether the channel has messages older than these.
        more: bool,
    },
    /// A request failed, but the session goes on. Meant to be shown to the user.
    Error {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    /// Assigned by the server, valid for this session only.
    pub id: u64,
    pub nickname: String,
    pub channel_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    /// Permanent, unlike user IDs.
    pub id: u64,
    pub name: String,
}

/// A chat message, live or from history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// Permanent, and increasing across all channels. Order messages by this and
    /// not by time, because the server's clock can jump.
    pub id: u64,
    pub channel_id: u64,
    /// The author's nickname when they wrote it. It proves nothing about who
    /// they are.
    pub author: String,
    pub text: String,
    pub ts_unix_ms: u64,
}
