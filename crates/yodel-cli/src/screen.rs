//! Turns events into lines of terminal output.

use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use yodel_client::{Event, Roster, sanitize};
use yodel_proto::Message;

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

    /// Returns the line to print, if the event calls for one.
    pub fn render(&self, event: &Event, roster: &Roster) -> Option<String> {
        match event {
            Event::UserJoined { user } => Some(format!("* {} joined", user.nickname)),
            Event::UserLeft { user } => Some(format!("* {} left", user.nickname)),
            // `join` says so itself.
            Event::UserMoved { user } if user.id == roster.user_id() => None,
            Event::UserMoved { user } => Some(format!(
                "* {} moved to {}",
                user.nickname,
                roster.channel_name(user.channel_id)
            )),
            Event::ChannelCreated { channel } => Some(format!("* new channel #{}", channel.name)),
            Event::Error { reason } => Some(format!("* {reason}")),
            // Would be far too much.
            Event::Talking { .. } => None,
            // `History` picks what to show of these, and `chat` renders it.
            Event::Chat { .. } | Event::History { .. } => None,
            // These go to stderr.
            Event::VoiceFailed { .. } | Event::Disconnected { .. } => None,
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
    let others = roster.users().filter(|u| u.id != roster.user_id());
    let others: Vec<_> = others.map(|u| u.nickname.as_str()).collect();
    let others = if others.is_empty() {
        "nobody else is here yet".to_string()
    } else {
        format!("also here: {}", others.join(", "))
    };
    format!(
        "* connected as {}\n* {others}\n* you are in {} — /help lists the commands",
        roster.me().nickname,
        roster.channel_name(roster.channel_id())
    )
}

/// One line per channel, with who is in it.
pub fn channels(roster: &Roster) -> String {
    let lines = roster.channels().map(|channel| {
        let here = if channel.id == roster.channel_id() {
            " (you are here)"
        } else {
            ""
        };
        let users = roster.users().filter(|u| u.channel_id == channel.id);
        let names: Vec<_> = users.map(|u| u.nickname.as_str()).collect();
        let separator = if names.is_empty() { "" } else { ": " };
        format!("* #{}{here}{separator}{}", channel.name, names.join(", "))
    });
    lines.collect::<Vec<_>>().join("\n")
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
        let roster = roster(&[user(1, "tim")]);
        let nova = user(7, "nova");
        let moved = |user: &User| Event::UserMoved {
            user: User {
                channel_id: CHESS,
                ..user.clone()
            },
        };
        let lines = [
            (
                Event::UserJoined { user: nova.clone() },
                Some("* nova joined"),
            ),
            (moved(&nova), Some("* nova moved to #chess")),
            (moved(&user(1, "tim")), None),
            (
                Event::ChannelCreated {
                    channel: channel(3, "games"),
                },
                Some("* new channel #games"),
            ),
            (Event::UserLeft { user: nova }, Some("* nova left")),
            (
                Event::Error {
                    reason: "no".into(),
                },
                Some("* no"),
            ),
        ];
        for (event, expected) in lines {
            assert_eq!(screen.render(&event, &roster).as_deref(), expected);
        }
    }

    #[test]
    fn lists_channels_with_their_users() {
        let max = User {
            channel_id: CHESS,
            ..user(3, "max")
        };
        let users = vec![user(1, "tim"), user(2, "nova"), max];
        let names = [(LOBBY_ID, "lobby"), (CHESS, "chess"), (3, "games")];
        let all = names.map(|(id, name)| channel(id, name)).to_vec();
        assert_eq!(
            channels(&Roster::new(1, users, all)),
            "* #lobby (you are here): tim, nova\n* #chess: max\n* #games"
        );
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
}
