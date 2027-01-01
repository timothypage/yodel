//! Who is connected, and which channels there are.

use std::collections::BTreeMap;

use yodel_proto::{Channel, ServerMsg, User};

use crate::{event::Event, sanitize::sanitize};

/// All names in it are safe to print.
#[derive(Debug, Clone)]
pub struct Roster {
    user_id: u64,
    /// By user ID, so in the order they joined.
    users: BTreeMap<u64, User>,
    channels: BTreeMap<u64, Channel>,
}

impl Roster {
    /// `users` must include us.
    ///
    /// # Panics
    ///
    /// Later methods do, if they don't.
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
        self.me().channel_id
    }

    pub fn me(&self) -> &User {
        &self.users[&self.user_id]
    }

    /// Everyone, including us, in the order they joined.
    pub fn users(&self) -> impl Iterator<Item = &User> {
        self.users.values()
    }

    /// Every channel, oldest first.
    pub fn channels(&self) -> impl Iterator<Item = &Channel> {
        self.channels.values()
    }

    pub fn has_channel(&self, channel_id: u64) -> bool {
        self.channels.contains_key(&channel_id)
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

    /// Whether we should play this user's voice.
    pub fn hears(&self, user_id: u64) -> bool {
        user_id != self.user_id
            && self
                .users
                .get(&user_id)
                .is_some_and(|user| user.channel_id == self.channel_id())
    }

    /// Takes in a message from the server. Returns what to tell the user, and
    /// anyone we no longer hear.
    #[must_use]
    pub(crate) fn apply(&mut self, msg: ServerMsg) -> (Option<Event>, Option<u64>) {
        let event = match msg {
            ServerMsg::UserJoined { user } => Event::UserJoined {
                user: self.add_user(&user),
            },
            ServerMsg::ChannelCreated { channel } => Event::ChannelCreated {
                channel: self.add_channel(&channel),
            },
            // `move_to` has already handled this. We may even have moved again
            // since, so this could be out of date.
            ServerMsg::UserMoved { user_id, .. } | ServerMsg::UserLeft { user_id }
                if user_id == self.user_id =>
            {
                return (None, None);
            }
            ServerMsg::UserMoved {
                user_id,
                channel_id,
            } => {
                let heard = self.hears(user_id);
                let Some(user) = self.users.get_mut(&user_id) else {
                    return (None, None);
                };
                user.channel_id = channel_id;
                let user = user.clone();
                let silenced = (heard && !self.hears(user_id)).then_some(user_id);
                return (Some(Event::UserMoved { user }), silenced);
            }
            ServerMsg::UserLeft { user_id } => {
                let silenced = self.hears(user_id).then_some(user_id);
                let user = self.users.remove(&user_id);
                return (user.map(|user| Event::UserLeft { user }), silenced);
            }
            ServerMsg::Chat { message } => Event::Chat { message },
            ServerMsg::History {
                channel_id,
                messages,
                more,
            } => Event::History {
                channel_id,
                messages,
                more,
            },
            ServerMsg::Error { reason } => Event::Error {
                reason: sanitize(&reason),
            },
            // Only meaningful as the reply to Hello.
            ServerMsg::Welcome { .. } | ServerMsg::Rejected { .. } => return (None, None),
        };
        (Some(event), None)
    }

    /// Moves us to another channel. Returns the users we no longer hear.
    #[must_use]
    pub(crate) fn move_to(&mut self, channel_id: u64) -> Vec<u64> {
        let heard: Vec<u64> = self.users.keys().copied().collect();
        let heard: Vec<u64> = heard.into_iter().filter(|id| self.hears(*id)).collect();
        if let Some(me) = self.users.get_mut(&self.user_id) {
            me.channel_id = channel_id;
        }
        heard.into_iter().filter(|id| !self.hears(*id)).collect()
    }

    fn add_user(&mut self, user: &User) -> User {
        let user = User {
            nickname: sanitize(&user.nickname),
            ..*user
        };
        self.users.insert(user.id, user.clone());
        user
    }

    fn add_channel(&mut self, channel: &Channel) -> Channel {
        let channel = Channel {
            id: channel.id,
            name: sanitize(&channel.name),
        };
        self.channels.insert(channel.id, channel.clone());
        channel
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

    /// Takes in a message, and returns whom we no longer hear.
    fn silenced(roster: &mut Roster, msg: ServerMsg) -> Option<u64> {
        roster.apply(msg).1
    }

    #[test]
    fn we_hear_others_in_our_channel() {
        let mut roster = roster();
        assert_eq!(heard(&roster), [NOVA]);
        assert_eq!(silenced(&mut roster, moved(MAX, LOBBY)), None);
        assert_eq!(heard(&roster), [NOVA, MAX]);
        assert_eq!(silenced(&mut roster, moved(NOVA, CHESS)), Some(NOVA));
        assert_eq!(heard(&roster), [MAX]);
        let left = |user_id| ServerMsg::UserLeft { user_id };
        assert_eq!(silenced(&mut roster, left(MAX)), Some(MAX));
        assert_eq!(heard(&roster), [0; 0]);
        // We didn't hear Nova when she left.
        assert_eq!(silenced(&mut roster, left(NOVA)), None);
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
        for channel_id in [CHESS, LOBBY] {
            assert_eq!(roster.apply(moved(ME, channel_id)), (None, None));
            assert_eq!(roster.channel_id(), LOBBY);
        }
    }

    #[test]
    fn events_describe_the_whole_user() {
        let mut roster = roster();
        let mut event = |msg| roster.apply(msg).0;
        let max = user(MAX, "max", LOBBY);
        assert_eq!(
            event(moved(MAX, LOBBY)),
            Some(Event::UserMoved { user: max.clone() })
        );
        let left = ServerMsg::UserLeft { user_id: MAX };
        assert_eq!(event(left.clone()), Some(Event::UserLeft { user: max }));
        // Nobody we know.
        assert_eq!(event(left), None);
        assert_eq!(event(moved(MAX, LOBBY)), None);
    }

    #[test]
    fn finds_channels_by_name() {
        let mut roster = roster();
        let games = channel(3, "games");
        let _ = roster.apply(ServerMsg::ChannelCreated { channel: games });
        assert_eq!(roster.find_channel("games"), Some(3));
        assert_eq!(roster.find_channel("nope"), None);
        assert!(roster.has_channel(3) && !roster.has_channel(4));
    }

    #[test]
    fn names_are_safe_to_print() {
        let users = vec![user(ME, "ti\x1b[2Jm", LOBBY)];
        let mut roster = Roster::new(ME, users, vec![channel(LOBBY, "lob\nby")]);
        assert_eq!(roster.me().nickname, "ti[2Jm");
        assert_eq!(roster.channel_name(LOBBY), "#lobby");
        let joined = ServerMsg::UserJoined {
            user: user(NOVA, "no\nva", LOBBY),
        };
        let expected = user(NOVA, "nova", LOBBY);
        assert_eq!(
            roster.apply(joined).0,
            Some(Event::UserJoined { user: expected })
        );
    }
}
