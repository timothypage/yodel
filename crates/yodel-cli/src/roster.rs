//! Who is connected, and which channels there are.

use std::collections::BTreeMap;

use yodel_proto::{Channel, ServerMsg, User};

use crate::screen::sanitize;

/// Shared between the tasks that read input, print messages, and play voice.
/// Don't print while holding its lock: a paused terminal would hold up voice.
///
/// All names in it are safe to print.
pub struct Roster {
    user_id: u64,
    /// By user ID, so in the order they joined.
    users: BTreeMap<u64, User>,
    channels: BTreeMap<u64, Channel>,
}

impl Roster {
    /// `users` must include us.
    pub fn new(user_id: u64, users: Vec<User>, channels: Vec<Channel>) -> Self {
        let mut roster = Self {
            user_id,
            users: BTreeMap::new(),
            channels: BTreeMap::new(),
        };
        for user in users {
            roster.add_user(&user);
        }
        for channel in channels {
            roster.add_channel(&channel);
        }
        roster
    }

    pub fn user_id(&self) -> u64 {
        self.user_id
    }

    /// The channel we are in, counting moves the server hasn't confirmed yet.
    pub fn channel_id(&self) -> u64 {
        self.users[&self.user_id].channel_id
    }

    pub fn find_channel(&self, name: &str) -> Option<u64> {
        let channel = self.channels.values().find(|c| c.name == name)?;
        Some(channel.id)
    }

    /// The channel's name as shown to people, with a `#`.
    pub fn channel_name(&self, channel_id: u64) -> String {
        match self.channels.get(&channel_id) {
            Some(channel) => format!("#{}", channel.name),
            None => format!("channel {channel_id}"),
        }
    }

    pub fn nickname(&self, user_id: u64) -> String {
        match self.users.get(&user_id) {
            Some(user) => user.nickname.clone(),
            None => format!("user #{user_id}"),
        }
    }

    /// Nicknames of everyone but us, whatever channel they are in.
    pub fn others(&self) -> Vec<&str> {
        let others = self.users.values().filter(|u| u.id != self.user_id);
        others.map(|u| u.nickname.as_str()).collect()
    }

    /// Whether we should play this user's voice.
    pub fn hears(&self, user_id: u64) -> bool {
        user_id != self.user_id
            && self
                .users
                .get(&user_id)
                .is_some_and(|user| user.channel_id == self.channel_id())
    }

    /// Takes in news from the server. Returns a user we no longer hear.
    #[must_use]
    pub fn apply(&mut self, msg: &ServerMsg) -> Option<u64> {
        match msg {
            ServerMsg::UserJoined { user } => self.add_user(user),
            ServerMsg::ChannelCreated { channel } => self.add_channel(channel),
            // `move_to` has already handled this. We may even have moved again
            // since, so this could be out of date.
            ServerMsg::UserMoved { user_id, .. } | ServerMsg::UserLeft { user_id }
                if *user_id == self.user_id => {}
            ServerMsg::UserMoved {
                user_id,
                channel_id,
            } => {
                let heard = self.hears(*user_id);
                if let Some(user) = self.users.get_mut(user_id) {
                    user.channel_id = *channel_id;
                }
                return (heard && !self.hears(*user_id)).then_some(*user_id);
            }
            ServerMsg::UserLeft { user_id } => {
                let heard = self.hears(*user_id);
                self.users.remove(user_id);
                return heard.then_some(*user_id);
            }
            _ => {}
        }
        None
    }

    /// Moves us to another channel. Returns the users we no longer hear.
    #[must_use]
    pub fn move_to(&mut self, channel_id: u64) -> Vec<u64> {
        let heard: Vec<u64> = self.users.keys().copied().collect();
        let heard: Vec<u64> = heard.into_iter().filter(|id| self.hears(*id)).collect();
        if let Some(me) = self.users.get_mut(&self.user_id) {
            me.channel_id = channel_id;
        }
        heard.into_iter().filter(|id| !self.hears(*id)).collect()
    }

    /// One line per channel, with who is in it.
    pub fn list(&self) -> String {
        let lines = self.channels.values().map(|channel| {
            let here = if channel.id == self.channel_id() {
                " (you are here)"
            } else {
                ""
            };
            let users = self.users.values().filter(|u| u.channel_id == channel.id);
            let names: Vec<_> = users.map(|u| u.nickname.as_str()).collect();
            let separator = if names.is_empty() { "" } else { ": " };
            format!("* #{}{here}{separator}{}", channel.name, names.join(", "))
        });
        lines.collect::<Vec<_>>().join("\n")
    }

    fn add_user(&mut self, user: &User) {
        let user = User {
            nickname: sanitize(&user.nickname),
            ..*user
        };
        self.users.insert(user.id, user);
    }

    fn add_channel(&mut self, channel: &Channel) {
        let channel = Channel {
            id: channel.id,
            name: sanitize(&channel.name),
        };
        self.channels.insert(channel.id, channel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOBBY: u64 = 1;
    const CHESS: u64 = 2;
    const ME: u64 = 10;
    const NOVA: u64 = 11;
    const MAX: u64 = 12;

    fn user(id: u64, nickname: &str, channel_id: u64) -> User {
        User {
            id,
            nickname: nickname.into(),
            channel_id,
        }
    }

    fn channel(id: u64, name: &str) -> Channel {
        Channel {
            id,
            name: name.into(),
        }
    }

    /// Nova is with us in the lobby, and Max is in chess.
    fn roster() -> Roster {
        let users = vec![
            user(ME, "tim", LOBBY),
            user(NOVA, "nova", LOBBY),
            user(MAX, "max", CHESS),
        ];
        Roster::new(
            ME,
            users,
            vec![channel(LOBBY, "lobby"), channel(CHESS, "chess")],
        )
    }

    fn moved(user_id: u64, channel_id: u64) -> ServerMsg {
        ServerMsg::UserMoved {
            user_id,
            channel_id,
        }
    }

    fn heard(roster: &Roster) -> Vec<u64> {
        [ME, NOVA, MAX]
            .into_iter()
            .filter(|id| roster.hears(*id))
            .collect()
    }

    #[test]
    fn we_hear_others_in_our_channel() {
        let mut roster = roster();
        assert_eq!(heard(&roster), [NOVA]);
        assert_eq!(roster.apply(&moved(MAX, LOBBY)), None);
        assert_eq!(heard(&roster), [NOVA, MAX]);
        assert_eq!(roster.apply(&moved(NOVA, CHESS)), Some(NOVA));
        assert_eq!(heard(&roster), [MAX]);
        assert_eq!(
            roster.apply(&ServerMsg::UserLeft { user_id: MAX }),
            Some(MAX)
        );
        assert_eq!(heard(&roster), [0; 0]);
        // We didn't hear Nova when she left.
        assert_eq!(roster.apply(&ServerMsg::UserLeft { user_id: NOVA }), None);
    }

    #[test]
    fn moving_changes_who_we_hear_at_once() {
        let mut roster = roster();
        assert_eq!(roster.move_to(CHESS), [NOVA]);
        assert_eq!((roster.channel_id(), heard(&roster)), (CHESS, vec![MAX]));
        assert_eq!(roster.move_to(CHESS), [0; 0]);
    }

    #[test]
    fn late_confirmations_do_not_move_us_back() {
        let mut roster = roster();
        let _ = roster.move_to(CHESS);
        let _ = roster.move_to(LOBBY);
        assert_eq!(roster.apply(&moved(ME, CHESS)), None);
        assert_eq!(roster.channel_id(), LOBBY);
        assert_eq!(roster.apply(&moved(ME, LOBBY)), None);
        assert_eq!(roster.channel_id(), LOBBY);
    }

    #[test]
    fn lists_channels_with_their_users() {
        let mut roster = roster();
        let games = channel(3, "games");
        let _ = roster.apply(&ServerMsg::ChannelCreated { channel: games });
        assert_eq!(
            roster.list(),
            "* #lobby (you are here): tim, nova\n* #chess: max\n* #games"
        );
        assert_eq!(roster.find_channel("games"), Some(3));
        assert_eq!(roster.find_channel("nope"), None);
    }

    #[test]
    fn names_are_safe_to_print() {
        let users = vec![user(ME, "ti\x1b[2Jm", LOBBY)];
        let roster = Roster::new(ME, users, vec![channel(LOBBY, "lob\nby")]);
        assert_eq!(roster.list(), "* #lobby (you are here): ti[2Jm");
    }
}
