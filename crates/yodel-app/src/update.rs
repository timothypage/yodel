//! What the UI is told, as JSON. `ui/src/generated.ts` has the same types in
//! TypeScript, generated from these by a test below.

use serde::Serialize;
use yodel_client::Event;

/// One item of the stream that the UI subscribes to. The variants after
/// `Snapshot` are those of [`Event`], which documents them.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Update {
    /// Everything as it is now. Always the first one.
    Snapshot(Snapshot),
    UserJoined {
        user: User,
    },
    UserLeft {
        user: User,
    },
    UserMoved {
        user: User,
    },
    ChannelCreated {
        channel: Channel,
    },
    Chat {
        message: Message,
    },
    History {
        channel_id: u64,
        messages: Vec<Message>,
        more: bool,
    },
    Error {
        reason: String,
    },
    Talking {
        user_id: u64,
        talking: bool,
    },
    VoiceFailed {
        reason: String,
    },
    Disconnected {
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Which of the users is us.
    pub user_id: u64,
    /// In the order they joined.
    pub users: Vec<User>,
    /// Oldest first.
    pub channels: Vec<Channel>,
    pub mic: Mic,
    pub deafened: bool,
    /// Why there is no voice, if there isn't.
    pub voice_problem: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Mic {
    Unavailable,
    Failed,
    Off,
    On,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: u64,
    pub nickname: String,
    pub channel_id: u64,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: u64,
    pub channel_id: u64,
    pub author: String,
    /// Untrusted. Only ever show it as text.
    pub text: String,
    pub ts_unix_ms: u64,
}

impl From<Event> for Update {
    fn from(event: Event) -> Self {
        match event {
            Event::UserJoined { user } => Self::UserJoined { user: user.into() },
            Event::UserLeft { user } => Self::UserLeft { user: user.into() },
            Event::UserMoved { user } => Self::UserMoved { user: user.into() },
            Event::ChannelCreated { channel } => Self::ChannelCreated {
                channel: channel.into(),
            },
            Event::Chat { message } => Self::Chat {
                message: message.into(),
            },
            Event::History {
                channel_id,
                messages,
                more,
            } => Self::History {
                channel_id,
                messages: messages.into_iter().map(Into::into).collect(),
                more,
            },
            Event::Error { reason } => Self::Error { reason },
            Event::Talking { user_id, talking } => Self::Talking { user_id, talking },
            Event::VoiceFailed { reason } => Self::VoiceFailed { reason },
            Event::Disconnected { reason } => Self::Disconnected { reason },
        }
    }
}

impl From<yodel_client::MicState> for Mic {
    fn from(mic: yodel_client::MicState) -> Self {
        use yodel_client::MicState;
        match mic {
            MicState::Unavailable => Self::Unavailable,
            MicState::Failed => Self::Failed,
            MicState::Off => Self::Off,
            MicState::On => Self::On,
        }
    }
}

impl From<yodel_proto::User> for User {
    fn from(user: yodel_proto::User) -> Self {
        Self {
            id: user.id,
            nickname: user.nickname,
            channel_id: user.channel_id,
        }
    }
}

impl From<yodel_proto::Channel> for Channel {
    fn from(channel: yodel_proto::Channel) -> Self {
        Self {
            id: channel.id,
            name: channel.name,
        }
    }
}

impl From<yodel_proto::Message> for Message {
    fn from(message: yodel_proto::Message) -> Self {
        Self {
            id: message.id,
            channel_id: message.channel_id,
            author: message.author,
            text: message.text,
            ts_unix_ms: message.ts_unix_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use ts_rs::{Config, TS};

    use super::*;

    const GENERATED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/src/generated.ts");

    /// To bring the file up to date, run this with `UPDATE_TYPES=1`.
    #[test]
    fn the_typescript_types_are_up_to_date() {
        // JSON has no other kind of number. IDs count up from 1, and times are in
        // milliseconds, so they all stay far below where a double gets imprecise.
        let config = Config::new().with_large_int("number");
        let types = [
            Update::decl(&config),
            Snapshot::decl(&config),
            Mic::decl(&config),
            User::decl(&config),
            Channel::decl(&config),
            Message::decl(&config),
        ];
        let mut expected = String::from(
            "// Generated from crates/yodel-app/src/update.rs. To update it, run:\n\
             //   UPDATE_TYPES=1 cargo test -p yodel-app types\n",
        );
        expected += &format!(
            "\n/** In UTF-8. */\nexport const MAX_CHAT_BYTES = {};\n",
            yodel_proto::MAX_CHAT_BYTES
        );
        for declaration in types {
            expected += &format!("\nexport {declaration}\n");
        }

        if std::env::var_os("UPDATE_TYPES").is_some() {
            std::fs::write(GENERATED, &expected).unwrap();
        }
        let actual = std::fs::read_to_string(GENERATED).unwrap_or_default();
        assert!(
            actual == expected,
            "ui/src/generated.ts is out of date. Run: UPDATE_TYPES=1 cargo test -p yodel-app types"
        );
    }

    #[test]
    fn json_has_the_shape_the_types_promise() {
        let message = Message {
            id: 1,
            channel_id: 2,
            author: "tim".into(),
            text: "hi".into(),
            ts_unix_ms: 3,
        };
        assert_eq!(
            serde_json::to_string(&Update::Chat { message }).unwrap(),
            r#"{"type":"chat","message":{"id":1,"channelId":2,"author":"tim","text":"hi","tsUnixMs":3}}"#
        );
        let snapshot = Snapshot {
            user_id: 1,
            users: vec![],
            channels: vec![],
            mic: Mic::Off,
            deafened: false,
            voice_problem: None,
        };
        assert_eq!(
            serde_json::to_string(&Update::Snapshot(snapshot)).unwrap(),
            r#"{"type":"snapshot","userId":1,"users":[],"channels":[],"mic":"off","deafened":false,"voiceProblem":null}"#
        );
    }
}
