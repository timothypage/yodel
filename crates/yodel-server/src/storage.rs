//! Runs the database on a thread of its own, so that a slow disk never holds up
//! the rest of the server.
//!
//! Requests are handled strictly in order. A history request therefore sees
//! every message queued before it.

use std::{path::Path, thread};

use anyhow::{Context, Result};
use tokio::sync::{mpsc, oneshot};
use tracing::error;
use yodel_proto::{Channel, Message};

use crate::database::{Database, Page};

/// How many requests may wait for the disk.
const QUEUE_SIZE: usize = 1024;

/// A handle to the storage thread. The thread stops after [`Storage::shutdown`],
/// or once every handle is gone.
#[derive(Clone)]
pub struct Storage {
    queue: mpsc::Sender<Request>,
}

/// What the server needs to know from earlier runs.
pub struct Stored {
    pub channels: Vec<Channel>,
    pub last_message_id: u64,
}

enum Request {
    SaveMessage(Message),
    CreateChannel {
        name: String,
        answer: oneshot::Sender<Result<Option<Channel>>>,
    },
    History {
        channel_id: u64,
        before: Option<u64>,
        limit: u16,
        answer: oneshot::Sender<Result<Page>>,
    },
    Shutdown {
        answer: oneshot::Sender<Result<()>>,
    },
}

/// A place in the queue for one message.
pub struct Reservation<'a>(mpsc::Permit<'a, Request>);

impl Reservation<'_> {
    /// Queues the message. If saving fails later on, that is only logged.
    pub fn save(self, message: Message) {
        self.0.send(Request::SaveMessage(message));
    }
}

impl Storage {
    /// Opens the database in `dir` and starts the thread. Blocks while opening.
    pub fn start(dir: &Path) -> Result<(Self, Stored)> {
        let database = Database::open(dir)?;
        let stored = Stored {
            channels: database.channels()?,
            last_message_id: database.last_message_id()?,
        };
        let (queue, requests) = mpsc::channel(QUEUE_SIZE);
        thread::Builder::new()
            .name("storage".into())
            .spawn(move || run(database, requests))
            .context("failed to start the storage thread")?;
        Ok((Self { queue }, stored))
    }

    /// Reserves a place in the queue without waiting. `None` means the disk is
    /// far behind, or storage has shut down.
    pub fn try_reserve(&self) -> Option<Reservation<'_>> {
        self.queue.try_reserve().ok().map(Reservation)
    }

    #[allow(dead_code)] // until the server can create channels
    /// Returns once the channel is saved, or `None` if the name is taken.
    pub async fn create_channel(&self, name: String) -> Result<Option<Channel>> {
        self.ask(|answer| Request::CreateChannel { name, answer })
            .await
    }

    /// See [`Database::history`].
    pub async fn history(&self, channel_id: u64, before: Option<u64>, limit: u16) -> Result<Page> {
        self.ask(|answer| Request::History {
            channel_id,
            before,
            limit,
            answer,
        })
        .await
    }

    /// Handles everything already queued, then closes the database. Requests
    /// made after this fail.
    pub async fn shutdown(&self) -> Result<()> {
        self.ask(|answer| Request::Shutdown { answer }).await
    }

    async fn ask<T>(
        &self,
        request: impl FnOnce(oneshot::Sender<Result<T>>) -> Request,
    ) -> Result<T> {
        let (answer, answered) = oneshot::channel();
        self.queue
            .send(request(answer))
            .await
            .ok()
            .context("storage has shut down")?;
        answered.await.context("storage has shut down")?
    }
}

fn run(database: Database, mut requests: mpsc::Receiver<Request>) {
    // Whoever asked may have disconnected since, so unwanted answers are fine.
    while let Some(request) = requests.blocking_recv() {
        match request {
            Request::SaveMessage(message) => {
                if let Err(e) = database.insert_message(&message) {
                    error!(
                        message_id = message.id,
                        "failed to save a message, so history will lack it: {e:#}"
                    );
                }
            }
            Request::CreateChannel { name, answer } => {
                let _ = answer.send(database.insert_channel(&name));
            }
            Request::History {
                channel_id,
                before,
                limit,
                answer,
            } => {
                let _ = answer.send(database.history(channel_id, before, limit));
            }
            Request::Shutdown { answer } => {
                let _ = answer.send(database.close());
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;
    use yodel_proto::LOBBY_ID as LOBBY;

    use super::*;

    fn save(storage: &Storage, id: u64, channel_id: u64) {
        storage.try_reserve().unwrap().save(Message {
            id,
            channel_id,
            author: "tim".into(),
            text: format!("message {id}"),
            ts_unix_ms: id,
        });
    }

    fn ids(page: &Page) -> Vec<u64> {
        page.messages.iter().map(|m| m.id).collect()
    }

    #[tokio::test]
    async fn history_sees_messages_queued_before_it() {
        let dir = TempDir::new().unwrap();
        let (storage, _) = Storage::start(dir.path()).unwrap();
        for id in 1..=50 {
            save(&storage, id, LOBBY);
        }
        let page = storage.history(LOBBY, None, 2).await.unwrap();
        assert_eq!((ids(&page), page.more), (vec![49, 50], true));
    }

    #[tokio::test]
    async fn a_full_queue_refuses_reservations() {
        let dir = TempDir::new().unwrap();
        let (storage, _) = Storage::start(dir.path()).unwrap();
        let places: Vec<_> = (0..QUEUE_SIZE).map(|_| storage.try_reserve()).collect();
        assert!(places.iter().all(Option::is_some));
        assert!(storage.try_reserve().is_none());
        drop(places);
        assert!(storage.try_reserve().is_some());
    }

    #[tokio::test]
    async fn shutdown_saves_everything_queued() {
        let dir = TempDir::new().unwrap();
        let (storage, stored) = Storage::start(dir.path()).unwrap();
        assert_eq!(stored.last_message_id, 0);
        let chess = storage.create_channel("chess".into()).await.unwrap();
        for id in 1..=500 {
            save(&storage, id, LOBBY);
        }
        storage.shutdown().await.unwrap();

        // The old handle still exists, but the database is free to reopen.
        assert!(storage.try_reserve().is_none());
        assert!(storage.history(LOBBY, None, 1).await.is_err());
        let (storage, stored) = Storage::start(dir.path()).unwrap();
        assert_eq!(stored.last_message_id, 500);
        assert_eq!(stored.channels.last(), chess.as_ref());
        let page = storage.history(LOBBY, None, 100).await.unwrap();
        assert_eq!(ids(&page), (401..=500).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn two_creators_of_one_channel_get_one_channel() {
        let dir = TempDir::new().unwrap();
        let (storage, _) = Storage::start(dir.path()).unwrap();
        let (a, b) = tokio::join!(
            storage.create_channel("chess".into()),
            storage.create_channel("chess".into()),
        );
        assert_eq!((a.unwrap().is_some(), b.unwrap().is_some()), (true, false));
    }

    #[tokio::test]
    async fn a_failed_save_does_not_stop_later_ones() {
        let dir = TempDir::new().unwrap();
        let (storage, _) = Storage::start(dir.path()).unwrap();
        save(&storage, 1, 99); // no such channel
        save(&storage, 2, LOBBY);
        let page = storage.history(LOBBY, None, 20).await.unwrap();
        assert_eq!(ids(&page), [2]);
    }
}
