//! Yodel wire protocol: message types and framing, shared by server and client.
//!
//! This crate opens no sockets. Framing works over any tokio reader or writer,
//! so it can be tested in memory.

mod channel_name;
mod framing;
mod messages;
mod nickname;
mod voice;

pub use channel_name::{MAX_CHANNEL_NAME_CHARS, validate_channel_name};
pub use framing::{MAX_FRAME_SIZE, read_msg, write_msg};
pub use messages::{Channel, ClientMsg, Message, ServerMsg, User};
pub use nickname::{MAX_NICKNAME_CHARS, validate_nickname};
pub use voice::{DATAGRAM_SEND_BUFFER_BYTES, MAX_OPUS_BYTES, RelayedVoice, VoiceFrame};

/// Bumped on any incompatible message change. Checked in `ClientMsg::Hello`.
///
/// - 0: text chat
/// - 1: voice datagrams
/// - 2: channels and history
pub const PROTO_VERSION: u16 = 2;

/// TLS application protocol name. Stays the same when `PROTO_VERSION` goes up: a
/// mismatch here fails inside TLS, whereas a version mismatch gets a readable
/// rejection. Only a change to `Hello` itself would need a new name.
pub const ALPN: &[u8] = b"yodel/0";

/// The channel that always exists, where everyone starts.
pub const LOBBY_ID: u64 = 1;

/// Longest chat text, in bytes. Well below `MAX_FRAME_SIZE`, so that any text a
/// client can send still fits in a frame once the server adds its own fields.
pub const MAX_CHAT_BYTES: usize = 16 * 1024;

/// Default UDP port.
pub const DEFAULT_PORT: u16 = 5316;
