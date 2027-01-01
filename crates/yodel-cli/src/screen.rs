//! Turns server messages into lines of terminal output.

use std::collections::HashMap;

use jiff::{Timestamp, tz::TimeZone};
use yodel_proto::{ServerMsg, User};

pub struct Screen {
    time_zone: TimeZone,
    /// Departures carry only a user ID, so remember who is who.
    nicknames: HashMap<u64, String>,
}

impl Screen {
    pub fn new(time_zone: TimeZone) -> Self {
        Self {
            time_zone,
            nicknames: HashMap::new(),
        }
    }

    /// Describes who is here. The server may have changed our nickname, so this
    /// shows the final one.
    pub fn welcome(&mut self, user_id: u64, users: &[User]) -> String {
        let mut others = Vec::new();
        for user in users {
            let nickname = self.remember(user);
            if user.id != user_id {
                others.push(nickname);
            }
        }
        let others = if others.is_empty() {
            "nobody else is here yet".to_string()
        } else {
            format!("also here: {}", others.join(", "))
        };
        format!("* connected as {}\n* {others}", self.nickname(user_id))
    }

    /// Returns the line to print, if the message calls for one.
    pub fn render(&mut self, msg: ServerMsg) -> Option<String> {
        match msg {
            ServerMsg::Chat { message } => Some(format!(
                "[{}] {}: {}",
                self.clock(message.ts_unix_ms),
                sanitize(&message.author),
                sanitize(&message.text)
            )),
            ServerMsg::UserJoined { user } => Some(format!("* {} joined", self.remember(&user))),
            ServerMsg::UserLeft { user_id } => {
                let line = format!("* {} left", self.nickname(user_id));
                self.nicknames.remove(&user_id);
                Some(line)
            }
            ServerMsg::Error { reason } => Some(format!("* {}", sanitize(&reason))),
            // Not shown until the CLI has channels and history.
            ServerMsg::UserMoved { .. }
            | ServerMsg::ChannelCreated { .. }
            | ServerMsg::History { .. } => None,
            // Only meaningful as the reply to Hello.
            ServerMsg::Welcome { .. } | ServerMsg::Rejected { .. } => None,
        }
    }

    fn remember(&mut self, user: &User) -> String {
        let nickname = sanitize(&user.nickname);
        self.nicknames.insert(user.id, nickname.clone());
        nickname
    }

    fn nickname(&self, user_id: u64) -> String {
        match self.nicknames.get(&user_id) {
            Some(nickname) => nickname.clone(),
            None => format!("user #{user_id}"),
        }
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
    use yodel_proto::{LOBBY_ID, Message};

    use super::*;

    fn user(id: u64, nickname: &str) -> User {
        User {
            id,
            nickname: nickname.into(),
            channel_id: LOBBY_ID,
        }
    }

    fn chat(author: &str, text: &str, ts_unix_ms: u64) -> ServerMsg {
        ServerMsg::Chat {
            message: Message {
                id: 1,
                channel_id: LOBBY_ID,
                author: author.into(),
                text: text.into(),
                ts_unix_ms,
            },
        }
    }

    #[test]
    fn welcome_shows_our_final_name_and_the_others() {
        let mut screen = Screen::new(TimeZone::UTC);
        assert_eq!(
            screen.welcome(1, &[user(1, "tim-2")]),
            "* connected as tim-2\n* nobody else is here yet"
        );
        assert_eq!(
            screen.welcome(1, &[user(0, "tim"), user(1, "tim-2"), user(2, "nova")]),
            "* connected as tim-2\n* also here: tim, nova"
        );
    }

    #[test]
    fn renders_a_conversation() {
        let mut screen = Screen::new(TimeZone::UTC);
        let user = user(7, "nova");
        let ts = (14 * 3600 + 2 * 60 + 11) * 1000;
        let lines = [
            (ServerMsg::UserJoined { user }, "* nova joined"),
            (chat("nova", "hello", ts), "[14:02:11] nova: hello"),
            (ServerMsg::UserLeft { user_id: 7 }, "* nova left"),
            (ServerMsg::UserLeft { user_id: 7 }, "* user #7 left"),
            (
                chat("nova", "bad clock", u64::MAX),
                "[??:??:??] nova: bad clock",
            ),
        ];
        for (msg, expected) in lines {
            assert_eq!(screen.render(msg).as_deref(), Some(expected));
        }
    }

    #[test]
    fn shows_local_time() {
        let mut screen = Screen::new(TimeZone::fixed(jiff::tz::offset(2)));
        let line = screen.render(chat("nova", "hi", 0)).unwrap();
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
