//! Turns server messages into lines of terminal output.

use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use yodel_proto::{Message, ServerMsg};

use crate::roster::Roster;

pub struct Screen {
    time_zone: TimeZone,
    /// The day of the last chat message printed.
    day: Option<Date>,
}

impl Screen {
    pub fn new(time_zone: TimeZone) -> Self {
        Self {
            time_zone,
            day: None,
        }
    }

    /// Returns the line to print, if the message calls for one. `roster` must
    /// not have taken in the message yet, or we couldn't name who just left.
    pub fn render(&self, msg: &ServerMsg, roster: &Roster) -> Option<String> {
        match msg {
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
            // `History` picks what to show of these, and `chat` renders it.
            ServerMsg::Chat { .. } | ServerMsg::History { .. } => None,
            // Only meaningful as the reply to Hello.
            ServerMsg::Welcome { .. } | ServerMsg::Rejected { .. } => None,
        }
    }

    /// Returns the lines for these chat messages, with a day line wherever the
    /// date differs from that of the message printed before.
    pub fn chat(&mut self, messages: impl IntoIterator<Item = Message>) -> Vec<String> {
        let mut lines = Vec::new();
        for message in messages {
            let time = self.local_time(message.ts_unix_ms);
            if let Some(time) = &time
                && self.day != Some(time.date())
            {
                self.day = Some(time.date());
                lines.push(time.strftime("--- %a %-d %b ---").to_string());
            }
            let clock = match time {
                Some(time) => time.strftime("%H:%M:%S").to_string(),
                None => "??:??:??".to_string(),
            };
            lines.push(format!(
                "[{clock}] {}: {}",
                sanitize(&message.author),
                sanitize(&message.text)
            ));
        }
        lines
    }

    /// `None` if the timestamp is beyond what a calendar can hold.
    fn local_time(&self, ts_unix_ms: u64) -> Option<ZonedDateTime> {
        let ts = Timestamp::from_millisecond(i64::try_from(ts_unix_ms).ok()?).ok()?;
        Some(ts.to_zoned_datetime(self.time_zone.clone()))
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

    /// A message sent at a time like `2025-12-30T21:14:02Z`.
    fn chat(text: &str, time: &str) -> Message {
        let time: Timestamp = time.parse().unwrap();
        Message {
            id: 1,
            channel_id: LOBBY_ID,
            author: "nova".into(),
            text: text.into(),
            ts_unix_ms: time.as_millisecond() as u64,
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
    fn renders_news() {
        let screen = Screen::new(TimeZone::UTC);
        let mut roster = roster(&[user(1, "tim")]);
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
            (moved(7, CHESS), Some("* nova moved to #chess")),
            (moved(1, LOBBY_ID), None),
            (
                ServerMsg::ChannelCreated { channel: games },
                Some("* new channel #games"),
            ),
            (moved(7, 3), Some("* nova moved to #games")),
            (ServerMsg::UserLeft { user_id: 7 }, Some("* nova left")),
            (ServerMsg::UserLeft { user_id: 7 }, Some("* user #7 left")),
        ];
        for (msg, expected) in lines {
            assert_eq!(screen.render(&msg, &roster).as_deref(), expected);
            let _ = roster.apply(&msg);
        }
    }

    #[test]
    fn day_lines_mark_every_change_of_date() {
        let mut screen = Screen::new(TimeZone::UTC);
        let page = [
            chat("tomorrow?", "2025-12-30T21:14:02Z"),
            chat("sure", "2025-12-30T21:15:00Z"),
            chat("here", "2025-12-31T14:02:11Z"),
        ];
        assert_eq!(
            screen.chat(page),
            [
                "--- Tue 30 Dec ---",
                "[21:14:02] nova: tomorrow?",
                "[21:15:00] nova: sure",
                "--- Wed 31 Dec ---",
                "[14:02:11] nova: here",
            ]
        );
        // The day carries over between calls.
        assert_eq!(
            screen.chat([chat("hi", "2025-12-31T14:03:00Z")]),
            ["[14:03:00] nova: hi"]
        );
        // Going back to an older page changes the date too.
        assert_eq!(
            screen.chat([chat("old", "2025-12-01T08:00:00Z")]),
            ["--- Mon 1 Dec ---", "[08:00:00] nova: old"]
        );
        let bad_clock = Message {
            ts_unix_ms: u64::MAX,
            ..chat("bad clock", "2025-12-01T08:00:00Z")
        };
        assert_eq!(screen.chat([bad_clock]), ["[??:??:??] nova: bad clock"]);
    }

    #[test]
    fn times_and_day_lines_are_local() {
        let page = [
            chat("a", "2025-12-30T21:59:59Z"),
            chat("b", "2025-12-30T22:00:00Z"),
        ];
        let mut screen = Screen::new(TimeZone::fixed(jiff::tz::offset(2)));
        assert_eq!(
            screen.chat(page),
            [
                "--- Tue 30 Dec ---",
                "[23:59:59] nova: a",
                "--- Wed 31 Dec ---",
                "[00:00:00] nova: b",
            ]
        );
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
