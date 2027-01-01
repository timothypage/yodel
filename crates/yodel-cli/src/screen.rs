//! Turns server messages into lines of terminal output.

use jiff::{Timestamp, tz::TimeZone};
use yodel_proto::{Message, ServerMsg};

use crate::roster::Roster;

pub struct Screen {
    time_zone: TimeZone,
}

impl Screen {
    pub fn new(time_zone: TimeZone) -> Self {
        Self { time_zone }
    }

    /// Returns the line to print, if the message calls for one. `roster` must
    /// not have taken in the message yet, or we couldn't name who just left.
    pub fn render(&self, msg: &ServerMsg, roster: &Roster) -> Option<String> {
        match msg {
            ServerMsg::Chat { message } => {
                (message.channel_id == roster.channel_id()).then(|| self.chat(message))
            }
            ServerMsg::UserJoined { user } => {
                Some(format!("* {} joined", sanitize(&user.nickname)))
            }
            ServerMsg::UserLeft { user_id } => {
                Some(format!("* {} left", roster.nickname(*user_id)))
            }
            // We were told about our own move when we asked for it.
            ServerMsg::UserMoved { user_id, .. } if *user_id == roster.user_id() => None,
            ServerMsg::UserMoved {
                user_id,
                channel_id,
            } => Some(format!(
                "* {} moved to {}",
                roster.nickname(*user_id),
                roster.channel_name(*channel_id)
            )),
            ServerMsg::ChannelCreated { channel } => {
                Some(format!("* new channel #{}", sanitize(&channel.name)))
            }
            ServerMsg::Error { reason } => Some(format!("* {}", sanitize(reason))),
            // Not requested yet.
            ServerMsg::History { .. } => None,
            // Only meaningful as the reply to Hello.
            ServerMsg::Welcome { .. } | ServerMsg::Rejected { .. } => None,
        }
    }

    fn chat(&self, message: &Message) -> String {
        format!(
            "[{}] {}: {}",
            self.clock(message.ts_unix_ms),
            sanitize(&message.author),
            sanitize(&message.text)
        )
    }

    fn clock(&self, ts_unix_ms: u64) -> String {
        i64::try_from(ts_unix_ms)
            .ok()
            .and_then(|ms| Timestamp::from_millisecond(ms).ok())
            .map(|ts| {
                ts.to_zoned_datetime(self.time_zone.clone())
                    .strftime("%H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| "??:??:??".to_string())
    }
}

/// Describes who and where we are. The server may have changed our nickname, so
/// this shows the final one.
pub fn welcome(roster: &Roster) -> String {
    let others = roster.others();
    let others = if others.is_empty() {
        "nobody else is here yet".to_string()
    } else {
        format!("also here: {}", others.join(", "))
    };
    format!(
        "* connected as {}\n* {others}\n* you are in {} — /help lists the commands",
        roster.nickname(roster.user_id()),
        roster.channel_name(roster.channel_id())
    )
}

/// Removes control characters, so remote text can't move the cursor, fake other
/// lines, or otherwise drive the terminal.
pub fn sanitize(text: &str) -> String {
    text.replace('\t', " ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use yodel_proto::{Channel, LOBBY_ID, User};

    use super::*;

    const CHESS: u64 = 2;

    fn user(id: u64, nickname: &str) -> User {
        User {
            id,
            nickname: nickname.into(),
            channel_id: LOBBY_ID,
        }
    }

    fn channel(id: u64, name: &str) -> Channel {
        Channel {
            id,
            name: name.into(),
        }
    }

    /// We are user 1, in the lobby.
    fn roster(users: &[User]) -> Roster {
        let channels = vec![channel(LOBBY_ID, "lobby"), channel(CHESS, "chess")];
        Roster::new(1, users.to_vec(), channels)
    }

    fn chat(channel_id: u64, text: &str, ts_unix_ms: u64) -> ServerMsg {
        ServerMsg::Chat {
            message: Message {
                id: 1,
                channel_id,
                author: "nova".into(),
                text: text.into(),
                ts_unix_ms,
            },
        }
    }

    #[test]
    fn welcome_shows_our_final_name_the_others_and_our_channel() {
        assert_eq!(
            welcome(&roster(&[user(1, "tim-2")])),
            "* connected as tim-2\n* nobody else is here yet\n* you are in #lobby — /help lists the commands"
        );
        let users = [user(0, "tim"), user(1, "tim-2"), user(2, "nova")];
        let text = welcome(&roster(&users));
        assert!(text.contains("* also here: tim, nova\n"), "{text}");
    }

    #[test]
    fn renders_a_conversation() {
        let screen = Screen::new(TimeZone::UTC);
        let mut roster = roster(&[user(1, "tim")]);
        let ts = (14 * 3600 + 2 * 60 + 11) * 1000;
        let moved = |user_id, channel_id| ServerMsg::UserMoved {
            user_id,
            channel_id,
        };
        let games = channel(3, "games");
        let lines = [
            (
                ServerMsg::UserJoined {
                    user: user(7, "nova"),
                },
                Some("* nova joined"),
            ),
            (chat(LOBBY_ID, "hello", ts), Some("[14:02:11] nova: hello")),
            (chat(CHESS, "elsewhere", ts), None),
            (moved(7, CHESS), Some("* nova moved to #chess")),
            (moved(1, LOBBY_ID), None),
            (
                ServerMsg::ChannelCreated { channel: games },
                Some("* new channel #games"),
            ),
            (moved(7, 3), Some("* nova moved to #games")),
            (ServerMsg::UserLeft { user_id: 7 }, Some("* nova left")),
            (ServerMsg::UserLeft { user_id: 7 }, Some("* user #7 left")),
            (
                chat(LOBBY_ID, "bad clock", u64::MAX),
                Some("[??:??:??] nova: bad clock"),
            ),
        ];
        for (msg, expected) in lines {
            assert_eq!(screen.render(&msg, &roster).as_deref(), expected);
            let _ = roster.apply(&msg);
        }
    }

    #[test]
    fn shows_local_time() {
        let screen = Screen::new(TimeZone::fixed(jiff::tz::offset(2)));
        let roster = roster(&[user(1, "tim")]);
        let line = screen.render(&chat(LOBBY_ID, "hi", 0), &roster).unwrap();
        assert!(line.starts_with("[02:00:00]"), "{line}");
    }

    #[test]
    fn remote_text_cannot_control_the_terminal() {
        assert_eq!(
            sanitize("a\x1b[2Jb\r\n* nova left\tx"),
            "a[2Jb* nova left x"
        );
        assert_eq!(sanitize("héllo 🎶"), "héllo 🎶");
    }
}
