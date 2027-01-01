//! Decides which chat to show, and when, so that stored and live messages
//! appear once and in order.

use std::mem;

use yodel_proto::Message;

/// How many messages to ask for at a time.
const PAGE_MESSAGES: u16 = 20;

/// A request for one page of history.
#[derive(Debug, PartialEq, Eq)]
pub struct PageRequest {
    pub channel_id: u64,
    /// Only messages older than this one.
    pub before: Option<u64>,
    pub limit: u16,
}

/// The chat of the channel we are in. Shared between the tasks that read input
/// and print messages.
///
/// The requests it returns must all be sent, in order.
#[derive(Default)]
pub struct History {
    channel_id: u64,
    /// Requests not answered yet. Answers arrive in order, and only the last one
    /// matters: the others are from before we last moved.
    due: usize,
    /// Whether we are waiting for the channel's newest messages. Until they are
    /// shown, live ones are kept in `held`.
    holding: bool,
    held: Vec<Message>,
    /// The oldest message shown.
    oldest: Option<u64>,
    /// Whether the server has messages older than that.
    more: bool,
}

impl History {
    /// Starts over in another channel. Returns the request for its newest
    /// messages.
    #[must_use]
    pub fn enter(&mut self, channel_id: u64) -> PageRequest {
        *self = Self {
            channel_id,
            due: self.due,
            holding: true,
            held: Vec::new(),
            oldest: None,
            more: true,
        };
        self.request()
    }

    /// Returns the request for the messages before the oldest one shown, or
    /// explains why there is nothing to ask for.
    pub fn older(&mut self) -> Result<PageRequest, &'static str> {
        if self.due > 0 {
            Err("still waiting for earlier messages")
        } else if !self.more {
            Err("there are no earlier messages")
        } else {
            Ok(self.request())
        }
    }

    /// Takes in a live message. Returns it if it should be shown now.
    pub fn live(&mut self, message: Message) -> Option<Message> {
        if message.channel_id != self.channel_id {
            return None;
        }
        if self.holding {
            self.held.push(message);
            return None;
        }
        self.oldest.get_or_insert(message.id);
        Some(message)
    }

    /// Takes in the answer to a request. Returns the messages to show now.
    pub fn page(&mut self, mut messages: Vec<Message>, more: bool) -> Vec<Message> {
        self.due = self.due.saturating_sub(1);
        if self.due > 0 {
            return Vec::new();
        }
        self.more = more;
        self.holding = false;
        // Messages sent just before the server answered are in both.
        let newest = messages.last().map(|m| m.id);
        let held = mem::take(&mut self.held);
        messages.extend(held.into_iter().filter(|m| Some(m.id) > newest));
        if let Some(first) = messages.first() {
            self.oldest = Some(first.id);
        }
        messages
    }

    fn request(&mut self) -> PageRequest {
        self.due += 1;
        PageRequest {
            channel_id: self.channel_id,
            before: self.oldest,
            limit: PAGE_MESSAGES,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOBBY: u64 = 1;
    const CHESS: u64 = 2;

    fn message(channel_id: u64, id: u64) -> Message {
        Message {
            id,
            channel_id,
            author: "nova".into(),
            text: "hi".into(),
            ts_unix_ms: 0,
        }
    }

    fn lobby(ids: impl IntoIterator<Item = u64>) -> Vec<Message> {
        ids.into_iter().map(|id| message(LOBBY, id)).collect()
    }

    fn ids(messages: impl IntoIterator<Item = Message>) -> Vec<u64> {
        messages.into_iter().map(|m| m.id).collect()
    }

    fn request(channel_id: u64, before: Option<u64>) -> PageRequest {
        PageRequest {
            channel_id,
            before,
            limit: PAGE_MESSAGES,
        }
    }

    #[test]
    fn overlap_is_shown_once_and_in_order() {
        let mut history = History::default();
        assert_eq!(history.enter(LOBBY), request(LOBBY, None));
        for id in [5, 6, 8] {
            assert_eq!(history.live(message(LOBBY, id)), None);
        }
        assert_eq!(history.live(message(CHESS, 7)), None);
        assert_eq!(ids(history.page(lobby([3, 5, 6]), false)), [3, 5, 6, 8]);
        // From here on, live messages are shown at once.
        assert_eq!(ids(history.live(message(LOBBY, 9))), [9]);
        assert_eq!(history.live(message(CHESS, 10)), None);
    }

    #[test]
    fn returning_before_the_first_answer_uses_only_the_last() {
        let mut history = History::default();
        let _ = history.enter(LOBBY);
        assert_eq!(history.live(message(LOBBY, 2)), None);
        assert_eq!(history.enter(CHESS), request(CHESS, None));
        assert_eq!(history.enter(LOBBY), request(LOBBY, None));

        assert_eq!(ids(history.page(lobby([1, 2]), false)), [0; 0]);
        assert_eq!(history.live(message(LOBBY, 4)), None);
        assert_eq!(ids(history.page(vec![message(CHESS, 3)], false)), [0; 0]);
        assert_eq!(ids(history.page(lobby([1, 2]), false)), [1, 2, 4]);
    }

    #[test]
    fn pages_back_to_the_first_message() {
        let mut history = History::default();
        let _ = history.enter(LOBBY);
        assert!(history.older().is_err(), "still waiting");
        let _ = history.page(lobby(30..50), true);

        assert_eq!(history.older(), Ok(request(LOBBY, Some(30))));
        assert!(history.older().is_err(), "would show the same page twice");
        // Older pages don't hold up live chat.
        assert_eq!(ids(history.live(message(LOBBY, 50))), [50]);
        assert_eq!(ids(history.page(lobby(10..30), true)), ids(lobby(10..30)));

        assert_eq!(history.older(), Ok(request(LOBBY, Some(10))));
        let _ = history.page(lobby(1..10), false);
        assert_eq!(history.older(), Err("there are no earlier messages"));
    }

    #[test]
    fn moving_drops_an_older_page_still_on_its_way() {
        let mut history = History::default();
        let _ = history.enter(LOBBY);
        let _ = history.page(lobby(30..50), true);
        let _ = history.older();
        let _ = history.enter(CHESS);
        assert_eq!(ids(history.page(lobby(10..30), true)), [0; 0]);
        assert_eq!(history.live(message(CHESS, 51)), None);
        assert_eq!(ids(history.page(Vec::new(), false)), [51]);
    }

    /// The server answers a failed request with an empty page that has `more`.
    #[test]
    fn a_failed_request_releases_live_chat_and_can_be_retried() {
        let mut history = History::default();
        let _ = history.enter(LOBBY);
        assert_eq!(history.live(message(LOBBY, 5)), None);
        assert_eq!(ids(history.page(Vec::new(), true)), [5]);
        for _ in 0..2 {
            assert_eq!(history.older(), Ok(request(LOBBY, Some(5))));
            assert_eq!(ids(history.page(Vec::new(), true)), [0; 0]);
        }
    }
}
